//! Changing several work items at once. Each gets an ordinary pending edit of its own, and they
//! are saved together.

mod fields;
mod note;
mod progress;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Instant,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Render,
    Role, SharedString, Window,
    base::{ElementExt, TestSupportExt},
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        menu::{PopupMenu, PopupMenuItem},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    edits::{Change, Move, Person, Place, Step, Transition, shared_moves},
    forms::May,
    model::WorkItem,
};
use serde_json::{Value, json};

use super::{
    What,
    assignee::People,
    comment::{DISCARD, confirm, question},
    drop,
    form::Asked,
    status,
    status::UNKNOWN_OFFLINE,
    why,
};
use crate::{
    agents::is_agent,
    board::cannot_go,
    shell::{Shell, thousands},
    theme::ActiveRoles,
    ui::Titled,
};
pub(super) use progress::{Batch, saving};

/// Such as "1,000 work items".
pub fn work_items(count: usize) -> String {
    match count {
        1 => "1 work item".into(),
        count => format!("{} work items", thousands(count as u64)),
    }
}

/// A dialog for several work items. `is_changed` says whether closing it loses something.
pub(crate) fn show_dialog<V: Render>(
    title: impl Into<SharedString>,
    lose: &'static str,
    view: &Entity<V>,
    is_changed: impl Fn(&V, &App) -> bool + Clone + 'static,
    send: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    show_wide_dialog(title, px(520.), lose, view, is_changed, send, window, cx);
}

#[allow(
    clippy::too_many_arguments,
    reason = "only the function above and one dialog call it"
)]
pub(super) fn show_wide_dialog<V: Render>(
    title: impl Into<SharedString>,
    width: Pixels,
    lose: &'static str,
    view: &Entity<V>,
    is_changed: impl Fn(&V, &App) -> bool + Clone + 'static,
    send: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, view) = (title.into(), view.clone());
    window.open_dialog(cx, move |dialog, window, cx| {
        let (closing, sending) = (view.clone(), view.clone());
        let (is_changed, send) = (is_changed.clone(), send.clone());
        dialog
            .bg(cx.roles().menu)
            .titled(&title, width, window, cx)
            // A click next to it would throw away what someone filled in.
            .overlay_closable(false)
            .entrance(DialogEntrance::None)
            .on_cancel(move |_, window, cx| {
                let is_changed = is_changed(closing.read(cx), cx);
                if is_changed {
                    confirm(
                        lose,
                        DISCARD,
                        |window, cx| window.close_all_dialogs(cx),
                        window,
                        cx,
                    );
                }
                !is_changed
            })
            .on_ok(move |_, window, cx| {
                sending.update(cx, |view, cx| send(view, window, cx));
                // It closes itself when it is saved.
                false
            })
            .child(view.clone())
    });
}

/// The buttons at the bottom of such a dialog.
pub(crate) fn buttons(send: Button) -> AnyElement {
    let cancel = Button::new("cancel")
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx));
    let line = h_flex().justify_end().gap_2().child(cancel);
    line.child(send.primary()).into_any_element()
}

/// The same for one that asks Jira first: what can't be done now isn't there. The keyboard goes to
/// "Cancel" when another button goes away.
pub(super) fn buttons_now(
    cancel: &FocusHandle,
    others: impl IntoIterator<Item = Option<AnyElement>>,
) -> AnyElement {
    let cancel = Button::new("cancel")
        .label("Cancel")
        .track_focus(cancel)
        .on_click(|_, window, cx| window.close_dialog(cx));
    let line = h_flex().justify_end().items_center().gap_2().child(cancel);
    line.children(others.into_iter().flatten())
        .into_any_element()
}

/// Where one of them can go, or why Jirst doesn't know.
type Answered = (u64, Result<Vec<Transition>, String>);

/// Something that is done for several work items.
pub(super) type ActOnAll = fn(&mut Shell, Vec<u64>, &mut Window, &mut Context<Shell>);

impl Shell {
    /// Those that are here, as people see them.
    pub(super) fn items(&self, ids: &[u64], cx: &App) -> Vec<WorkItem> {
        if self.in_plan() {
            return ids.iter().filter_map(|id| self.item(*id)).collect();
        }
        let index = self.board_area.read(cx).index();
        let item = |id: &u64| {
            // The index knows the key, so each is read once.
            let Some(facts) = index.and_then(|index| index.item(*id)) else {
                return self.item(*id);
            };
            let found = {
                let store = self.copy.store.borrow();
                store.as_ref()?.work_item(&facts.key).ok()?
            };
            // A move or an answer to a new one can have changed the key.
            found.or_else(|| self.item(*id))
        };
        ids.iter().filter_map(item).collect()
    }

    /// Those that this person may change in this way. A message says how many stay as they are.
    pub(super) fn allowed(
        &self,
        ids: &[u64],
        may: fn(&May) -> bool,
        cx: &mut Context<Self>,
    ) -> Vec<WorkItem> {
        let mut all = self.items(ids, cx);
        let count = all.len();
        let mut spaces: HashMap<String, bool> = HashMap::new();
        all.retain(|item| {
            let is_known = spaces.get(&item.space_key).copied();
            is_known.unwrap_or_else(|| {
                let may = may(&self.may_with(item));
                spaces.insert(item.space_key.clone(), may);
                may
            })
        });
        match count - all.len() {
            0 => {}
            1 => self.say("1 work item stays as it is: you can't change it".into(), cx),
            left => {
                let left = work_items(left);
                self.say(
                    format!("{left} stay as they are: you can't change them"),
                    cx,
                );
            }
        }
        all
    }

    /// Saves changes of several work items, all or none, and shows them.
    pub(super) fn save_steps(
        &mut self,
        mut steps: Vec<Step>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        for step in &mut steps {
            step.item = self.id_now(step.item);
        }
        if steps.is_empty() {
            return Ok(());
        }
        if self.in_plan() {
            return self.put_in_plan(steps, cx);
        }
        let start = Instant::now();
        // Everything with this time is one change to the person who made it.
        let now = Utc::now();
        let mut seen = HashSet::new();
        let items = steps.iter().map(|step| step.item);
        let items: Vec<u64> = items.filter(|item| seen.insert(*item)).collect();
        let changes: Vec<(u64, Change)> = steps
            .iter()
            .filter(|step| matches!(step.change, Change::Status { .. } | Change::Rank { .. }))
            .map(|step| (step.item, step.change.clone()))
            .collect();
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store
                .add_chain(steps, now)
                .map_err(|error| error.to_string()),
            None => Err("Jirst is closing".into()),
        };
        saved?;
        self.show_edited(&items, &changes, cx);
        self.start_batch(now);
        self.refresh_status(cx);
        self.offer_common_parent(&changes, cx);
        self.board_area.update(cx, |area, _| area.time_since(start));
        Ok(())
    }

    /// Makes pending edits of the chosen steps of a scenario, which leave the plan. `items` are the
    /// ones they are about.
    pub(crate) fn save_scenario(
        &mut self,
        plan: &str,
        scenario: usize,
        steps: &[usize],
        items: &[u64],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let now = Utc::now();
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store
                .save_scenario(plan, scenario, steps, now)
                .map_err(|error| error.to_string()),
            None => Err("Jirst is closing".into()),
        };
        saved?;
        self.show_edited(items, &[], cx);
        self.start_batch(now);
        self.refresh_status(cx);
        Ok(())
    }

    /// The same, with a message when it doesn't work.
    pub(crate) fn save_all(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        if let Err(reason) = self.save_steps(steps, cx) {
            self.say_not_saved(reason, cx);
        }
    }

    /// Saves what someone moved on a timeline, and says what more came along.
    pub(crate) fn move_dates(
        &mut self,
        steps: Vec<Step>,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match self.save_steps(steps, cx) {
            Ok(()) => {
                if let Some(text) = text {
                    self.say(text, cx);
                }
            }
            Err(reason) => self.say_not_saved(reason, cx),
        }
    }

    /// Shows what changed on these work items, and has sync look at the edits.
    pub(super) fn show_edited(
        &mut self,
        items: &[u64],
        changes: &[(u64, Change)],
        cx: &mut Context<Self>,
    ) {
        self.read_edits(cx);
        let area = self.board_area.read(cx);
        let keys = items.iter().filter_map(|item| {
            let known = area.index().and_then(|index| index.item(*item));
            known.map_or_else(
                || self.item(*item).map(|item| item.key),
                |item| Some(item.key.to_string()),
            )
        });
        let mut keys: Vec<String> = keys.collect();
        let subtasks = self.subtask_keys(&keys);
        keys.extend(subtasks.iter().cloned());
        let changes = changes.iter().map(|(item, change)| (*item, change));
        self.board_area
            .update(cx, |area, cx| area.show_all_changes(changes, keys, cx));
        // A sub-task moves, goes and comes back with its parent.
        let is_theirs = |it: &u64| items.contains(it) || self.is_one_of(*it, &subtasks);
        if let Some(open) = self.panel.read(cx).item().filter(is_theirs) {
            self.panel
                .update(cx, |panel, cx| panel.show_changes(open, cx));
        }
        if let Some(sync) = &self.sync {
            sync.send(jirst_core::sync::Command::Send);
        }
    }

    /// Asks about the parent when these were its last sub-tasks.
    fn offer_common_parent(&mut self, changes: &[(u64, Change)], cx: &mut Context<Self>) {
        let area = self.board_area.read(cx);
        let done = changes.iter().filter_map(|(item, change)| {
            let to = drop::closes(change)?;
            Some((area.parent_to_finish(*item)?, *item, to))
        });
        let done: Vec<_> = done.collect();
        // With more parents this would be a row of questions.
        if let [(parent, item, to), others @ ..] = done.as_slice()
            && others.iter().all(|(other, ..)| other == parent)
        {
            self.offer_parent(*item, to.clone(), cx);
        }
    }

    /// Moves work items, each with a transition of its own. Those with a form ask for that first,
    /// once for all with the same transition. `ranked` get the place, in this order.
    pub(super) fn move_all(
        &mut self,
        ways: Vec<(u64, Transition)>,
        ranked: &[u64],
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut steps, mut asks) = (Vec::new(), HashSet::new());
        for (item, way) in ways {
            // It takes back an edit that waits.
            if way.id.is_empty() {
                if let Some(was) = self.item(item).as_ref().and_then(status::status_of) {
                    self.take_back_move(item, &was, way.to, cx);
                }
                continue;
            }
            if way.has_form && !self.in_plan() {
                asks.insert(item);
                self.ask_later(item, way, place.filter(|_| ranked.contains(&item)));
                continue;
            }
            if let Some(change) = self.move_change(item, &way, None) {
                let after = Vec::new();
                steps.push(Step {
                    item,
                    change,
                    after,
                });
            }
        }
        // ponytail: when only some have a form, those come next to the others at that place, and not
        // between them. Keeping the order would need a form for each place.
        if let Some(place) = place {
            let ranked = ranked.iter().filter(|it| !asks.contains(it)).copied();
            steps.extend(self.rank_steps(&ranked.collect::<Vec<_>>(), place, cx));
        }
        self.save_all(steps, cx);
        self.next_form(window, cx);
    }

    pub(crate) fn rank_steps(&self, items: &[u64], place: Place, cx: &App) -> Vec<Step> {
        let changes = self.board_area.read(cx).rank_changes(items, place);
        let step = |(item, change)| Step {
            item,
            change,
            after: Vec::new(),
        };
        changes.into_iter().map(step).collect()
    }

    /// Adds a work item to the form that asks for the same.
    pub(super) fn ask_later(&mut self, item: u64, transition: Transition, then: Option<Place>) {
        let space = |id: u64| Some(self.item_in_jira(id)?.space_key);
        // Two workflows can use the same id for something else.
        let is_same = |it: &Asked| {
            let (a, b) = (&it.transition, &transition);
            (&a.id, &a.name, &a.to.id, it.then) == (&b.id, &b.name, &b.to.id, then)
                && space(it.items[0]) == space(item)
        };
        let at = self.editing.forms.iter().position(is_same);
        match at.and_then(|at| self.editing.forms.get_mut(at)) {
            Some(asked) => asked.items.push(item),
            None => self.editing.forms.push_back(Asked {
                items: vec![item],
                transition,
                then,
            }),
        }
    }

    /// Saves a move that someone filled in for several work items.
    pub(super) fn save_moves(
        &mut self,
        items: &[u64],
        transition: &Transition,
        answers: Value,
        comment: Option<Change>,
        then: Option<Place>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut steps = Vec::new();
        for item in items {
            let change = self.move_change(*item, transition, Some(answers.clone()));
            // Gone, or somebody moved it there in the meantime.
            let Some(change) =
                change.filter(|it| transition.looped || !matches!(it, Change::Action { .. }))
            else {
                continue;
            };
            let at = steps.len();
            steps.push(Step {
                item: *item,
                change,
                after: Vec::new(),
            });
            let comment = comment.as_ref().zip(self.item(*item));
            let comment = comment.and_then(|(comment, item)| self.comment_for(&item, comment));
            steps.extend(comment.map(|change| Step {
                item: *item,
                change,
                after: vec![at],
            }));
        }
        if steps.is_empty() {
            return Err("They have this status already".into());
        }
        if let Some(place) = then {
            steps.extend(self.rank_steps(items, place, cx));
        }
        self.save_steps(steps, cx)
    }

    /// Does what a drop of several cards means.
    pub(crate) fn drop_several(
        &mut self,
        moves: Vec<(u64, Option<Transition>)>,
        ranked: &[u64],
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ways = moves
            .into_iter()
            .filter_map(|(item, way)| Some((item, way?)));
        self.move_all(ways.collect(), ranked, place, window, cx);
    }

    /// Tells the board where these can go. Asks Jira about those that Jirst doesn't know.
    pub(crate) fn ask_all_moves(&mut self, items: &[u64], cx: &mut Context<Self>) {
        let (mut answers, mut unknown) = (Vec::new(), Vec::new());
        for item in items {
            match self.known_moves(*item) {
                Some(known) => answers.push((*item, Ok(self.with_way_back(*item, known)))),
                None => unknown.push(*item),
            }
        }
        let area = self.board_area.clone();
        area.update(cx, |area, cx| area.know_moves(answers, cx));
        if unknown.is_empty() {
            return;
        }
        let ids = unknown.clone();
        let asking = self.ask_all_transitions(unknown, cx);
        cx.spawn(async move |this, cx| {
            let answers = asking.await;
            // The answers can open a form.
            drop::let_go(&this, &ids, cx).await;
            let _ = this.update(cx, |shell, cx| {
                let answers = shell.outside_plan(cx, |shell, _| {
                    let answers = answers.into_iter().map(|(item, answer)| {
                        (item, answer.map(|all| shell.with_way_back(item, all)))
                    });
                    answers.collect()
                });
                let area = shell.board_area.clone();
                area.update(cx, |area, cx| area.know_moves(answers, cx));
            });
        })
        .detach();
    }

    /// One after the other, because a hundred questions at once would slow everything down.
    pub(super) fn ask_all_transitions(
        &self,
        items: Vec<u64>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Task<Vec<Answered>> {
        let in_plan = self.in_plan();
        cx.spawn(async move |this, cx| {
            let mut answers = Vec::new();
            let mut is_offline = false;
            for item in items {
                let asking = match is_offline {
                    true => None,
                    false => this
                        .update(cx, |shell, cx| match in_plan {
                            true => shell.ask_transitions(item, cx),
                            false => shell.outside_plan(cx, |it, cx| it.ask_transitions(item, cx)),
                        })
                        .ok(),
                };
                let answer = match asking {
                    Some(asking) => asking.await,
                    None => Err(ApiError::Offline),
                };
                is_offline |= matches!(answer, Err(ApiError::Offline));
                let answer = answer.map_err(|error| match error {
                    ApiError::Offline => UNKNOWN_OFFLINE.into(),
                    error => why(&error),
                });
                answers.push((item, answer));
            }
            answers
        })
    }

    /// Opens a menu with every status that at least one of these can go to.
    pub(crate) fn choose_status_of(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.allowed(&items, |may| may.transition, cx);
        let items: Vec<u64> = items.iter().map(|item| item.id).collect();
        let (mut known, mut unknown) = (Vec::new(), Vec::new());
        for item in &items {
            match self.known_moves(*item) {
                Some(all) => known.push((*item, all)),
                None => unknown.push(*item),
            }
        }
        if unknown.is_empty() {
            return self.show_statuses(known, window, cx);
        }
        let waiting = PopupMenu::build(window, cx, |menu, _, _| {
            let line = PopupMenuItem::new("Asking Jira…").disabled(true);
            menu.accessibility_label("Change status").item(line)
        });
        self.float(What::Card(waiting.clone()), window, cx);
        let asking = self.ask_all_transitions(unknown, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answers = asking.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                let open = shell.editing.floating.as_ref();
                // Someone closed it.
                if !open.is_some_and(|open| matches!(&open.what, What::Card(it) if *it == waiting))
                {
                    return;
                }
                let mut failed = None;
                for (item, answer) in answers {
                    match answer {
                        Ok(all) => known.push((item, all)),
                        Err(reason) => {
                            failed = Some(reason);
                            // It counts as one that can't go anywhere.
                            known.push((item, Vec::new()));
                        }
                    }
                }
                if let Some(reason) = failed {
                    shell.say(reason, cx);
                }
                shell.show_statuses(known, window, cx);
            });
        })
        .detach();
    }

    fn show_statuses(
        &mut self,
        known: Vec<(u64, Vec<Transition>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut shown: HashMap<u64, String> = HashMap::new();
        let known = known.into_iter().map(|(item, all)| {
            let status = self.item(item).as_ref().and_then(status::status_of);
            shown.insert(item, status.map(|it| it.id).unwrap_or_default());
            (item, self.with_way_back(item, all))
        });
        let known: Vec<(u64, Vec<Transition>)> = known.collect();
        let all: Vec<(u64, &[Transition])> = known.iter().map(|(id, all)| (*id, &**all)).collect();
        let mut moves = shared_moves(&all);
        for one in &mut moves {
            // Those that are there already have nothing to do.
            one.can.retain(|(id, _)| shown[id] != one.to.id);
            one.cannot.retain(|id| shown[id] != one.to.id);
        }
        moves.retain(|it| !it.can.is_empty());
        // Two spaces can each have a "Done" of their own.
        let mut names: HashMap<String, usize> = HashMap::new();
        for one in &moves {
            *names.entry(one.to.name.clone()).or_default() += 1;
        }
        let spaces: Vec<Option<String>> = moves
            .iter()
            .map(|one| (names[&one.to.name] > 1).then(|| self.spaces_of(one, cx)))
            .collect();
        let shell = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label("Change status").min_w(px(240.));
            let menu = menu.max_h(px(360.)).scrollable(true);
            if moves.is_empty() {
                let line = PopupMenuItem::new("You can't move these work items");
                return menu.item(line.disabled(true));
            }
            let moves = moves.into_iter().zip(spaces);
            moves.fold(menu, |menu, (one, space)| {
                let shell = shell.clone();
                let mut label = one.to.name.clone();
                let some: Vec<String> = space.into_iter().chain(some_can(&one)).collect();
                let some = (!some.is_empty()).then(|| some.join(", "));
                label.extend(some.iter().map(|some| format!(", {some}")));
                if one.can.iter().any(|(_, way)| way.has_form) {
                    label += ", asks for more information";
                }
                let to = one.to.clone();
                let line = PopupMenuItem::element(move |_, cx| {
                    let some = some.clone().map(|some| {
                        let some = div().flex_shrink_0().text_xs().child(some);
                        some.text_color(cx.roles().text_muted)
                    });
                    let line = h_flex().w_full().justify_between().gap_4();
                    line.child(status::lozenge(&to)).children(some)
                });
                menu.item(
                    line.accessibility_label(label)
                        .on_click(move |_, window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                shell.go_to(one.clone(), window, cx);
                            });
                        }),
                )
            })
        });
        self.float(What::Card(menu), window, cx);
    }

    /// The keys of the spaces that these are in.
    fn spaces_of(&self, one: &Move, cx: &App) -> String {
        let index = self.board_area.read(cx).index();
        let mut spaces: Vec<&str> = Vec::new();
        for (item, _) in &one.can {
            let key = index.and_then(|index| Some(&*index.item(*item)?.key));
            if let Some((space, _)) = key.and_then(|key| key.rsplit_once('-'))
                && !spaces.contains(&space)
            {
                spaces.push(space);
            }
        }
        spaces.join(", ")
    }

    fn go_to(&mut self, to: Move, window: &mut Window, cx: &mut Context<Self>) {
        if !to.cannot.is_empty() {
            let keys = self.items(&to.cannot, cx).into_iter();
            let keys: Vec<String> = keys.map(|item| item.key).collect();
            if !keys.is_empty() {
                self.say(cannot_go(&keys, &to.to.name), cx);
            }
        }
        self.move_all(to.can, &[], None, window, cx);
    }

    /// Opens the list of people for all of these.
    pub(crate) fn choose_assignee_of(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = self.items(&items, cx);
        let Some(first) = all.first() else { return };
        let who = |item: &WorkItem| Person::of(&item.fields["assignee"]).map(|it| it.id);
        let now = who(first);
        // The check mark is at whoever has all of them. "" is nobody and nothing in the list.
        let current = match all.iter().all(|item| who(item) == now) {
            true => now,
            false => Some(String::new()),
        };
        let shell = cx.weak_entity();
        let choose = Rc::new(
            move |who: Option<Person>, window: &mut Window, cx: &mut App| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.close_floating(window, cx);
                    let steps = shell.assignments(&items, who.clone(), cx);
                    let Some(title) = shell.asks_about_agents(&steps, cx) else {
                        return shell.save_all(steps, cx);
                    };
                    let weak = cx.weak_entity();
                    let act = move |_: &mut Window, cx: &mut App| {
                        let _ = weak.update(cx, |shell, cx| shell.save_all(steps.clone(), cx));
                    };
                    let buttons = ("Assign", "Cancel", ButtonVariant::Primary);
                    question(title, buttons, act, window, cx);
                });
            },
        );
        let list = People::list(self, first.key.clone(), current, None, choose, window, cx);
        // The line below the list is drawn here.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        self.float(What::Assignee(list), window, cx);
    }

    /// What to ask before this gives several to an agent: each one starts a session, and those
    /// aren't free. In a plan nothing starts yet, and its review shows each change first.
    pub(crate) fn asks_about_agents(&self, steps: &[Step], cx: &App) -> Option<String> {
        let is_for_agent = |step: &&Step| matches!(&step.change, Change::Assignee { to: Some(to), .. } if is_agent(&to.id, cx));
        let count = steps.iter().filter(is_for_agent).count();
        (count > 1 && !self.in_plan()).then(|| format!("This can start {count} agent sessions"))
    }

    pub(crate) fn assign_all(
        &mut self,
        items: Vec<u64>,
        to: Option<Person>,
        cx: &mut Context<Self>,
    ) {
        let steps = self.assignments(&items, to, cx);
        self.save_all(steps, cx);
    }

    /// What changes when these go to someone.
    fn assignments(&self, items: &[u64], to: Option<Person>, cx: &mut Context<Self>) -> Vec<Step> {
        let id = |person: &Option<Person>| person.as_ref().map(|it| it.id.clone());
        let steps = self.allowed(items, |may| may.assign, cx);
        let steps = steps.into_iter().filter_map(|item| {
            let from = Person::of(&item.fields["assignee"]);
            let to = to.clone();
            (id(&from) != id(&to)).then_some(Step {
                item: item.id,
                change: Change::Assignee { from, to },
                after: Vec::new(),
            })
        });
        steps.collect()
    }

    /// Starts or stops watching.
    pub(crate) fn watch_all(&mut self, items: Vec<u64>, on: bool, cx: &mut Context<Self>) {
        let steps = self.items(&items, cx).into_iter();
        let steps = steps.filter(|item| (item.fields["watches"]["isWatching"] == true) != on);
        let steps = steps.map(|item| Step {
            item: item.id,
            change: Change::Watch {
                person: self.me(),
                on,
            },
            after: Vec::new(),
        });
        let steps: Vec<Step> = steps.collect();
        self.save_all(steps, cx);
    }

    /// Starts watching, or stops when all of these are watched already.
    pub(crate) fn toggle_watch(&mut self, items: Vec<u64>, cx: &mut Context<Self>) {
        if self.refuses_in_plan(cx) {
            return;
        }
        if !self.site_has(jirst_core::store::Store::has_watchers) {
            return self.say("Watching is turned off on this site".into(), cx);
        }
        let mut all = self.items(&items, cx);
        // Those have no "Watch" in their menu either.
        all.retain(|it| self.closed(it).is_none());
        let is_on = all
            .iter()
            .all(|it| it.fields["watches"]["isWatching"] == true);
        self.watch_all(all.iter().map(|it| it.id).collect(), !is_on, cx);
    }

    /// Adds or removes the flag that everyone sees. `note` becomes a comment after that, and
    /// an internal note on a request from a customer.
    pub fn flag(
        &mut self,
        items: Vec<u64>,
        on: bool,
        note: Option<Value>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let area = self.board_area.read(cx);
        let field = area.names().and_then(|names| names.flag_field());
        let Some(field) = field.map(String::from) else {
            return Err("This site has no field for flags".into());
        };
        let items: Vec<u64> = items
            .into_iter()
            .filter(|id| area.is_flagged(*id) != on)
            .collect();
        let known = area.index().and_then(|index| index.named_in(&field).next());
        // The one choice of that field. Jira calls it "Impediment" in every language.
        let flag = known.map_or_else(
            || json!({"value": "Impediment"}),
            |it| json!({"id": &*it.id, "value": &*it.name}),
        );
        let mut steps = Vec::new();
        for item in self.allowed(&items, |may| may.edit, cx) {
            let (mut add, mut remove) = (Vec::new(), Vec::new());
            match on {
                true => add.push(flag.clone()),
                false => remove = item.fields[&field].as_array().cloned().unwrap_or_default(),
            }
            let at = steps.len();
            steps.push(Step {
                item: item.id,
                change: Change::Items {
                    field: field.clone(),
                    name: "Flag".into(),
                    add,
                    remove,
                },
                after: Vec::new(),
            });
            let note = note.as_ref().map(|note| Change::AddComment {
                body: note::with_flag(on, note),
                to_customer: false,
                reply_to: None,
            });
            let note = note.and_then(|note| self.comment_for(&item, &note));
            steps.extend(note.map(|change| Step {
                item: item.id,
                change,
                after: vec![at],
            }));
        }
        self.save_steps(steps, cx)
    }

    pub(crate) fn has_several_bar(&self, cx: &App) -> bool {
        let has_place = self.screens.view().is_none() || self.work_table(cx).is_some();
        has_place && !self.several(cx).is_empty()
    }

    /// What is selected and what someone can do with it, below the cards or the rows.
    pub(crate) fn several_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_several_bar(cx) {
            return None;
        }
        let count = self.several(cx).len();
        let all: [(&str, &str, ActOnAll); 5] = [
            ("several-status", "Change status", Shell::choose_status_of),
            ("several-fields", "Edit fields", Shell::edit_fields),
            ("several-assign", "Assign to", Shell::choose_assignee_of),
            ("several-comment", "Comment", Shell::comment_on),
            ("several-more", "More actions", Shell::open_menu_of_several),
        ];
        // A plan keeps no comments.
        let all = all.into_iter();
        let all = all.filter(|(id, ..)| !self.in_plan() || *id != "several-comment");
        let actions = all.map(|(id, label, act)| {
            let drawn = Rc::new(Cell::new(Bounds::default()));
            let button = drawn.clone();
            let line = Button::new(id).ghost().small().label(label);
            let line = line.on_click(cx.listener(move |shell, _, window, cx| {
                let items = shell.several(cx);
                shell.choose_above(button.get(), act, items, window, cx);
            }));
            let line = div().child(line);
            line.on_prepaint(move |bounds, _, _| drawn.set(bounds))
        });
        let clear = Button::new("several-clear")
            .ghost()
            .small()
            .label("Clear selection")
            .on_click(cx.listener(|shell, _, window, cx| {
                if let Some(table) = shell.work_table(cx) {
                    table.update(cx, |table, cx| table.clear_ticks(cx));
                    return table.focus_handle(cx).focus(window, cx);
                }
                let area = shell.board_area.clone();
                let has_panel = shell.panel.read(cx).item().is_some();
                area.update(cx, |area, cx| area.select_less(has_panel, cx));
                // This button is gone.
                area.read(cx).focus.clone().focus(window, cx);
            }));
        let text = format!("{} selected", thousands(count as u64));
        let roles = cx.roles();
        let height = self.editing.several_height.clone();
        let bar = h_flex()
            .id("several")
            .role(Role::Toolbar)
            .aria_label(text.clone())
            .test_support()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_1p5()
            .gap_x_1()
            .border_t_1()
            .border_color(roles.line)
            .bg(roles.raised)
            .child(
                div()
                    .mr_2()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(text),
            )
            .children(actions.collect::<Vec<_>>())
            .child(div().flex_1())
            .child(clear)
            .on_prepaint(move |bounds, window, _| {
                // The bar of a new work item is above it.
                if height.replace(bounds.size.height) != bounds.size.height {
                    window.refresh();
                }
            });
        Some(bar.into_any_element())
    }
}

/// Such as "3 of 4 can go there". `None` when all of them can.
fn some_can(to: &Move) -> Option<String> {
    let (can, all) = (to.can.len(), to.can.len() + to.cannot.len());
    let (can, count) = (thousands(can as u64), thousands(all as u64));
    (to.can.len() < all).then(|| format!("{can} of {count} can go there"))
}
