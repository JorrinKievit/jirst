//! Moving work items to another space, work type or parent, and what they need for that.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    Role, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        form, h_flex,
        menu::{PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    edits::{Change, MoveTo, StatusRef, Step},
    facts::Named,
    forms::{Form, May, Purpose},
    model::{Reference, WorkItem},
    search::shares_parents,
};
use serde_json::{Value, json};

use super::{
    What, ask,
    fitting::{Row, answers, can_fill, chosen, field_for, json_of, lost, missing},
    many::{buttons_now, show_dialog, work_items},
    note,
    pending::{Act, acts},
    remove::{Closed, closed, count, is_subtask, said},
    why,
};
use crate::{
    board::card::{shown_key, work_type_of},
    create::{first_status, fits, form_here, form_in_jira, id_of, quoted},
    fields::{FieldEditor, FieldEvent, FieldPlace, Help},
    shell::Shell,
    theme::ActiveRoles,
    ui::{WorkType, problem, web_link},
};

/// Jira's API asks for both.
pub(crate) fn may_move(may: &May) -> bool {
    may.move_away && may.change_many
}

/// The space and work type of a form, by id.
type About = (String, String);

/// What a work type should be in another space, when it can.
#[derive(Clone)]
struct Wish {
    id: String,
    name: String,
    level: i64,
}

/// The work type of a space that comes closest.
fn closest(types: &[Named], wish: &Wish, levels: &HashMap<String, i64>) -> Option<Named> {
    let level = |it: &&Named| levels.get(&*it.id).copied().unwrap_or(0);
    let mut same_level = types.iter().filter(|it| level(it) == wish.level);
    let by_id = types.iter().find(|it| *it.id == *wish.id);
    by_id
        // Every team-managed space has its own "Task".
        .or_else(|| same_level.clone().find(|it| *it.name == *wish.name))
        .or_else(|| same_level.next())
        .or_else(|| types.iter().find(|it| level(it) == 0))
        .cloned()
}

/// The status that takes the place of one that isn't there.
fn instead(old: &StatusRef, all: &[StatusRef]) -> Option<StatusRef> {
    let category = |it: &StatusRef| it.json["statusCategory"]["key"].clone();
    let by_name = all
        .iter()
        .find(|it| it.name.eq_ignore_ascii_case(&old.name));
    by_name
        .or_else(|| all.iter().find(|it| category(it) == category(old)))
        .or_else(|| first_status(all))
        .cloned()
}

/// Work items with one work type, which get the same one.
struct Group {
    /// The work type that they have.
    name: String,
    items: Vec<WorkItem>,
    kind: Option<Named>,
    level: i64,
    type_editor: Option<Entity<FieldEditor>>,
    /// Of a sub-task.
    parent: Option<Row>,
    /// The id of a status that isn't there, and the one in its place.
    statuses: Vec<(String, Row)>,
    fields: Vec<Row>,
    /// Required fields that Jirst can't fill in.
    blocked: Vec<String>,
    lost: Vec<String>,
}

impl Group {
    fn rows(&self) -> impl Iterator<Item = &Row> {
        let statuses = self.statuses.iter().map(|(_, row)| row);
        self.parent.iter().chain(statuses).chain(&self.fields)
    }
}

enum State {
    Asking,
    Failed(SharedString),
    Ready,
}

struct MoveDialog {
    shell: WeakEntity<Shell>,
    groups: Vec<Group>,
    /// The word on the button.
    verb: &'static str,
    /// The id of the one that they go to.
    space: String,
    /// The space, and the work types once they are known, that nobody chose.
    began: (String, Vec<String>),
    space_editor: Option<Entity<FieldEditor>>,
    /// Those of that space. Empty until they are known.
    types: Vec<Named>,
    levels: HashMap<String, i64>,
    forms: HashMap<About, Form>,
    state: State,
    /// What happens to what belongs to them.
    notes: Vec<String>,
    problem: Option<SharedString>,
    cancel: FocusHandle,
    /// The keyboard still has to go to the first field.
    is_new: bool,
    _asking: Task<()>,
    _choosing: Vec<Subscription>,
    _typing: Vec<Subscription>,
}

fn space_of(item: &WorkItem) -> &str {
    item.fields["project"]["id"].as_str().unwrap_or_default()
}

fn kind_of(item: &WorkItem) -> &str {
    item.fields["issuetype"]["id"].as_str().unwrap_or_default()
}

impl Shell {
    pub(crate) fn move_items(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_as(items, None, None, window, cx);
    }

    /// Makes a sub-task a work item of its own, or the other way around.
    pub(crate) fn convert(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let subtasks = self.subtasks_of(&now);
        if !subtasks.is_empty() {
            return self.say(has_subtasks(&now.key), cx);
        }
        let level = if is_subtask(&now) { 0 } else { -1 };
        let levels = self.levels();
        let types = {
            let store = self.copy.store.borrow();
            let types = store
                .as_ref()
                .and_then(|it| it.create_types(space_of(&now)).ok()?);
            types.unwrap_or_default()
        };
        // Without one here, the dialog asks Jira.
        let kind = types
            .iter()
            .find(|it| levels.get(&*it.id).copied().unwrap_or(0) == level);
        let wish = Wish {
            id: kind.map(|it| it.id.to_string()).unwrap_or_default(),
            name: String::new(),
            level,
        };
        let title = match level {
            0 => format!("Convert {} to a work item", now.key),
            _ => format!("Convert {} to a sub-task", now.key),
        };
        self.move_as(vec![item], Some(wish), Some(title), window, cx);
    }

    /// Opens the page of Jira that does it, for someone whom the API doesn't let.
    pub(crate) fn move_in_browser(&self, item: u64, cx: &mut Context<Self>) {
        let site = &self.session().credentials.site;
        cx.open_url(&move_url(site, item));
    }

    fn move_as(
        &mut self,
        items: Vec<u64>,
        wish: Option<Wish>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = self.whole(&items, may_move, cx);
        let Some(first) = all.first() else { return };
        let name = match all.as_slice() {
            [one] => format!("Move {}", one.key),
            all => format!("Move {}", work_items(all.len())),
        };
        let space = space_of(first).to_string();
        let levels = self.levels();
        let mut groups: Vec<Group> = Vec::new();
        for item in all {
            let name = item.fields["issuetype"]["name"]
                .as_str()
                .unwrap_or_default();
            match groups.iter_mut().find(|it| it.name == name) {
                Some(group) => group.items.push(item),
                None => {
                    let wish = wish.clone().unwrap_or_else(|| Wish {
                        id: kind_of(&item).into(),
                        name: name.into(),
                        level: self.level_of(&item),
                    });
                    groups.push(Group {
                        name: name.into(),
                        kind: Some(Named {
                            id: wish.id.into(),
                            name: wish.name.into(),
                        }),
                        level: wish.level,
                        items: vec![item],
                        type_editor: None,
                        parent: None,
                        statuses: Vec::new(),
                        fields: Vec::new(),
                        blocked: Vec::new(),
                        lost: Vec::new(),
                    });
                }
            }
        }
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let shell = cx.weak_entity();
        let view = cx.new(|cx| MoveDialog {
            shell,
            groups,
            verb: if title.is_some() { "Convert" } else { "Move" },
            began: (space.clone(), Vec::new()),
            space,
            space_editor: None,
            types: Vec::new(),
            levels,
            forms: HashMap::new(),
            state: State::Asking,
            notes: Vec::new(),
            problem: None,
            cancel: cx.focus_handle(),
            is_new: true,
            _asking: Task::ready(()),
            _choosing: Vec::new(),
            _typing: Vec::new(),
        });
        show_dialog(
            title.unwrap_or(name),
            "Discard what you filled in?",
            &view,
            MoveDialog::is_changed,
            MoveDialog::send,
            window,
            cx,
        );
        // It reads this shell.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.load(window, cx));
        });
    }

    /// Gives a work item another work type at once, or `None` when it needs more than that.
    fn type_at_once(&self, item: &WorkItem, kind: &Named) -> Option<Change> {
        let levels = self.levels();
        let level = |id: &str| levels.get(id).copied().unwrap_or(0);
        let (was, will) = (level(kind_of(item)), level(&kind.id));
        // Jira only takes this through a move.
        if was != will && (was < 0 || will < 0 || !item.fields["parent"].is_null()) {
            return None;
        }
        let form = {
            let store = self.copy.store.borrow();
            form_here(store.as_ref()?, space_of(item), &kind.id)?
        };
        let status = StatusRef::of(&item.fields["status"])?;
        let is_there = form.statuses.iter().any(|it| it.id == status.id);
        (is_there && missing(item, &form).is_empty()).then(|| Change::Field {
            field: "issuetype".into(),
            name: "Work type".into(),
            from: item.fields["issuetype"].clone(),
            to: json!({"id": &*kind.id, "name": &*kind.name, "subtask": will < 0}),
        })
    }

    /// Opens the work types that a work item can get.
    pub(crate) fn choose_type(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let types = {
            let store = self.copy.store.borrow();
            store
                .as_ref()
                .and_then(|it| it.create_types(space_of(&now)).ok()?)
        };
        let may = self.may_with(&now);
        let Some(types) = types else {
            // It asks Jira.
            return match may_move(&may) {
                true => self.move_items(vec![item], window, cx),
                false => self.say("Jirst doesn't know these work types yet".into(), cx),
            };
        };
        let is_new = jirst_core::edits::is_new(item);
        let current = kind_of(&now).to_string();
        let children = self.children_of(&now, cx).len();
        let lines = types.into_iter().filter_map(|kind| {
            let is_current = *kind.id == *current;
            let at_once = self
                .type_at_once(&now, &kind)
                .filter(|_| may.edit && children == 0);
            let can = is_current || at_once.is_some() || (may_move(&may) && !is_new);
            can.then_some((kind, is_current, at_once))
        });
        let lines: Vec<_> = lines.collect();
        if lines.iter().all(|(_, is_current, _)| *is_current) {
            return self.say("You can't change the work type of this one".into(), cx);
        }
        let names = self.board_area.read(cx).names();
        let icons = lines
            .iter()
            .map(|(kind, ..)| names.map_or(WorkType::Other, |names| work_type_of(&kind.id, names)));
        let icons: Vec<WorkType> = icons.collect();
        let shell = cx.weak_entity();
        let level_of: HashMap<String, i64> = self.levels();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label("Change work type").min_w(px(200.));
            let lines = lines.into_iter().zip(icons);
            lines.fold(menu, |menu, ((kind, is_current, at_once), icon)| {
                let shell = shell.clone();
                let label = match is_current || at_once.is_some() {
                    true => kind.name.to_string(),
                    false => format!("{}…", kind.name),
                };
                let text = label.clone();
                let line = PopupMenuItem::element(move |_, cx| {
                    let line = h_flex().w_full().gap_2().child(icon.icon(cx));
                    line.child(text.clone())
                });
                let level = level_of.get(&*kind.id).copied().unwrap_or(0);
                let line = line.accessibility_label(label).checked(is_current);
                menu.item(line.on_click(move |_, window, cx| {
                    if is_current {
                        return;
                    }
                    let (at_once, kind) = (at_once.clone(), kind.clone());
                    let _ = shell.update(cx, |shell, cx| match at_once {
                        Some(change) => _ = shell.edit(item, change, cx),
                        None => {
                            let wish = Wish {
                                id: kind.id.to_string(),
                                name: kind.name.to_string(),
                                level,
                            };
                            shell.move_as(vec![item], Some(wish), None, window, cx);
                        }
                    });
                }))
            })
        });
        self.float(What::Card(menu), window, cx);
    }

    /// The line in the panel about a work item that can't be changed now.
    pub(crate) fn closed_line(&self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.item(id)?;
        let edits = &self.editing.edits;
        let (text, button) = match closed(&item, edits)? {
            Closed::Moving(space) => {
                let edit = edits
                    .iter()
                    .find(|it| it.item == id && matches!(it.change, Change::Move(_)));
                let stops = edit.filter(|edit| {
                    let acts = acts(edit, chrono::Utc::now());
                    acts.iter().any(|act| matches!(act, Act::Discard(_)))
                });
                let stop = stops.map(|edit| edit.id).map(|edit| {
                    Button::new("stop-move").label("Stop").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.act_on(edit, Act::Discard("Discard"), window, cx);
                        },
                    ))
                });
                let text = match space.is_empty() {
                    true => "Moving…".to_string(),
                    false => format!("Moving to {space}…"),
                };
                (format!("{text} You can change it again after that."), stop)
            }
            Closed::Archived => {
                // A sub-task comes back with its parent.
                let is_below = is_subtask(&item);
                let parent = || {
                    let parent = self.item(item.fields["parent"]["id"].as_str()?.parse().ok()?)?;
                    (self.closed(&parent) == Some(Closed::Archived)).then_some(parent)
                };
                let whole = if is_below {
                    parent()
                } else {
                    Some(item.clone())
                };
                let mut text = "This work item is archived, so nobody can change it.".to_string();
                if is_below {
                    text += " It comes back with its parent";
                    if let Some(it) = &whole {
                        text += &format!(", {}", shown_key(&it.key));
                    }
                    text += ".";
                }
                let whole = whole.filter(|it| self.may_with(it).administer);
                let restore = whole.map(|whole| {
                    let label = match is_below {
                        true => format!("Restore {}", shown_key(&whole.key)),
                        false => "Restore".into(),
                    };
                    let id = whole.id;
                    Button::new("restore-item")
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.restore(vec![id], cx)))
                });
                (text, restore)
            }
        };
        let line = h_flex()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .p_2()
            .rounded(cx.theme().radius)
            .bg(cx.roles().sunken)
            .text_sm()
            .child(
                div()
                    .id("closed")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .child(text)
                    .test_support(),
            )
            .children(button.map(Button::small));
        Some(line.into_any_element())
    }
}

fn move_url(site: &jirst_core::site::SiteUrl, item: u64) -> String {
    format!("{site}/secure/MoveIssue!default.jspa?id={item}")
}

fn has_subtasks(key: &str) -> String {
    format!(
        "{} has sub-tasks of its own, so it can't become one",
        shown_key(key)
    )
}

/// What the dialog needs of a space.
struct Answer {
    types: Vec<Named>,
    forms: HashMap<About, Form>,
}

impl MoveDialog {
    fn is_changed(&self, cx: &App) -> bool {
        let mut rows = self.groups.iter().flat_map(Group::rows);
        let (space, kinds) = &self.began;
        *space != self.space
            || (!kinds.is_empty() && *kinds != self.kinds())
            || rows.any(|row| row.editor.read(cx).is_changed(cx))
    }

    /// The ids of the work types that they get.
    fn kinds(&self) -> Vec<String> {
        let kind = |it: &Group| it.kind.as_ref().map(|it| it.id.to_string());
        self.groups.iter().filter_map(kind).collect()
    }

    fn wishes(&self) -> Vec<Wish> {
        let wish = |group: &Group| Wish {
            id: group.kind.as_ref().map_or("", |it| &it.id).into(),
            name: match &group.kind {
                Some(kind) if !kind.name.is_empty() => kind.name.to_string(),
                _ => group.name.clone(),
            },
            level: group.level,
        };
        self.groups.iter().map(wish).collect()
    }

    /// Gets what is needed to go to this space, from the local copy or from Jira.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        // An answer about what was chosen before is too late.
        self._asking = Task::ready(());
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        let (space, wishes, levels) = (self.space.clone(), self.wishes(), self.levels.clone());
        let own = self.groups.iter().flat_map(|group| &group.items);
        let own: HashSet<About> = own
            .map(|item| (space_of(item).into(), kind_of(item).into()))
            .collect();
        let mut forms = std::mem::take(&mut self.forms);
        let types = {
            let store = shell.copy.store.borrow();
            let types = store
                .as_ref()
                .and_then(|it| it.create_types(&space).ok()?)
                .filter(|types| !types.is_empty());
            let chosen = types.iter().flat_map(|types| {
                let kinds = wishes.iter().filter_map(|it| closest(types, it, &levels));
                kinds.map(|kind| (space.clone(), kind.id.to_string()))
            });
            for about in chosen.chain(own.iter().cloned()) {
                if !forms.contains_key(&about)
                    && let Some(store) = store.as_ref()
                    && let Some(form) = form_here(store, &about.0, &about.1)
                {
                    forms.insert(about, form);
                }
            }
            types
        };
        let types = types.or_else(|| (!self.types.is_empty()).then(|| self.types.clone()));
        let is_here = types.as_ref().is_some_and(|types| {
            let mut kinds = wishes.iter().filter_map(|it| closest(types, it, &levels));
            kinds.all(|kind| forms.contains_key(&(space.clone(), kind.id.to_string())))
        });
        if let Some(types) = types.clone().filter(|_| is_here) {
            return self.show(Answer { types, forms }, window, cx);
        }
        let questions = shell.editing.questions.clone();
        let asking = ask(
            questions,
            move |jira| {
                let types = match types {
                    Some(types) => types,
                    None => jira.work_types(&space)?,
                };
                for wish in &wishes {
                    let Some(kind) = closest(&types, wish, &levels) else {
                        continue;
                    };
                    let about = (space.clone(), kind.id.to_string());
                    if let Entry::Vacant(place) = forms.entry(about) {
                        place.insert(form_in_jira(jira, &space, &kind.id)?);
                    }
                }
                for about in own {
                    // Without it, Jirst can't say what gets lost, and the move still works.
                    if !forms.contains_key(&about)
                        && let Ok(form) = form_in_jira(jira, &about.0, &about.1)
                    {
                        forms.insert(about, form);
                    }
                }
                Ok(Answer { types, forms })
            },
            cx,
        );
        self.state = State::Asking;
        self.show_space(window, cx);
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(answer) => this.show(answer, window, cx),
                Err(error) => {
                    let text = match error {
                        ApiError::Offline => {
                            "Jirst doesn't know this space yet, and there's no connection".into()
                        }
                        error => why(&error),
                    };
                    this.state = State::Failed(text.into());
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    /// Without priorities: the id of a space or status can be that of a priority too.
    fn plain_place(&self, kind: &str, cx: &App) -> Option<FieldPlace> {
        let shell = self.shell.upgrade()?;
        let place = shell.read(cx).form_place(&self.space, kind, cx)?;
        let help = Help {
            work_types: place.help.work_types.clone(),
            ..Help::default()
        };
        Some(FieldPlace {
            help: Rc::new(help),
            ..place
        })
    }

    /// The list of spaces. It stays, because the keyboard can be on it.
    fn show_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shell), None) = (self.shell.upgrade(), &self.space_editor) else {
            return;
        };
        let Some(place) = self.plain_place("", cx) else {
            return;
        };
        let named = |it: &Reference| Named {
            id: it.id.as_str().into(),
            name: it.name.as_str().into(),
        };
        let shell = shell.read(cx);
        let mut all: Vec<Named> = shell.spaces_to_create().iter().map(named).collect();
        let now = shell.spaces().iter().find(|it| it.id == self.space);
        let now = now.map(named);
        if let Some(now) = now.clone().filter(|now| !all.contains(now)) {
            all.insert(0, now);
        }
        let now = now.map_or(Value::Null, |it| json_of(&it));
        let field = field_for("project", "Space", FieldKind::Choice(all));
        let editor = cx.new(|cx| FieldEditor::new(&field, &now, place, window, cx));
        self._choosing.push(
            cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
                if let (FieldEvent::Changed, Some(space)) = (event, chosen(editor, cx))
                    && space != this.space
                {
                    this.space = space;
                    this.types.clear();
                    this.load(window, cx);
                }
            }),
        );
        self.space_editor = Some(editor);
    }

    fn show(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        self.show_space(window, cx);
        let is_other_space = self.types != answer.types;
        (self.types, self.forms) = (answer.types, answer.forms);
        let wishes = self.wishes();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        if self.types.is_empty() {
            let text = "You can't create work items in this space";
            self.state = State::Failed(text.into());
            return cx.notify();
        }
        self._typing.clear();
        let mut groups = std::mem::take(&mut self.groups);
        let is_only = groups.len() == 1;
        for (group, wish) in groups.iter_mut().zip(&wishes) {
            let kind = closest(&self.types, wish, &self.levels);
            group.kind = kind.clone();
            let Some(kind) = kind else {
                let text = format!("This space has no work type for {}", group.name);
                self.state = State::Failed(text.into());
                self.groups = groups;
                return cx.notify();
            };
            group.level = self.levels.get(&*kind.id).copied().unwrap_or(0);
            let shows = group.type_editor.as_ref().and_then(|it| chosen(it, cx));
            if (is_other_space || shows.as_deref() != Some(&*kind.id))
                && let Some(place) = self.plain_place(&kind.id, cx)
            {
                let name = match is_only {
                    true => "Work type".to_string(),
                    false => format!("{} becomes", group.name),
                };
                let all = FieldKind::WorkType(self.types.clone());
                let field = field_for("issuetype", name, all);
                let now = json_of(&kind);
                let editor = cx.new(|cx| FieldEditor::new(&field, &now, place, window, cx));
                self._choosing.push(cx.subscribe_in(
                    &editor,
                    window,
                    |this, editor, event, window, cx| {
                        if *event == FieldEvent::Changed {
                            this.chose_type(editor, window, cx);
                        }
                    },
                ));
                group.type_editor = Some(editor);
            }
            if is_other_space {
                // A sub-task is in the space of its parent.
                group.parent = None;
            }
            self.fill(group, &kind, window, cx);
        }
        self.groups = groups;
        self.notes = self.notes(shell.read(cx), cx);
        self.state = State::Ready;
        if std::mem::take(&mut self.is_new) {
            self.began.1 = self.kinds();
            let mut parents = self.groups.iter().filter_map(|it| it.parent.as_ref());
            let empty = parents.find(|it| it.editor.read(cx).value(cx).is_err());
            let first = empty.map(|it| &it.editor).or(self.space_editor.as_ref());
            if let Some(first) = first {
                first.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    fn chose_type(
        &mut self,
        editor: &Entity<FieldEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = chosen(editor, cx);
        let kind = kind.and_then(|id| self.types.iter().find(|it| *it.id == *id).cloned());
        let mut groups = self.groups.iter_mut();
        let group = groups.find(|it| it.type_editor.as_ref() == Some(editor));
        if let (Some(group), Some(kind)) = (group, kind)
            && group.kind.as_ref() != Some(&kind)
        {
            group.level = self.levels.get(&*kind.id).copied().unwrap_or(0);
            group.kind = Some(kind);
            self.load(window, cx);
        }
    }

    /// Asks only for what these need for this work type.
    fn fill(
        &mut self,
        group: &mut Group,
        kind: &Named,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let about = (self.space.clone(), kind.id.to_string());
        let Some((form, shell)) = self.forms.get(&about).cloned().zip(self.shell.upgrade()) else {
            return;
        };
        let (Some(place), Some(plain)) = (
            shell.read(cx).form_place(&self.space, &kind.id, cx),
            self.plain_place(&kind.id, cx),
        ) else {
            return;
        };
        // What someone filled in for the other work type stays when it fits.
        let typed = group
            .rows()
            .filter(|row| row.editor.read(cx).is_changed(cx));
        let typed = typed.filter_map(|row| {
            let value = row.editor.read(cx).value(cx).ok()?;
            Some((row.field.id.clone(), value))
        });
        let typed: HashMap<String, Value> = typed.collect();
        let mut row = |field: FormField, now: Value, place: &FieldPlace, cx: &mut Context<Self>| {
            let typed = typed.get(&field.id).filter(|it| fits(&field.kind, it));
            let now = typed.cloned().unwrap_or(now);
            let editor = cx.new(|cx| FieldEditor::new(&field, &now, place.clone(), window, cx));
            self._typing.push(
                cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                    FieldEvent::Save(_) => this.send(window, cx),
                    FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                    FieldEvent::Changed => {
                        this.problem = None;
                        cx.notify();
                    }
                }),
            );
            Row { field, editor }
        };
        group.parent = (group.level < 0).then(|| {
            let is_here = |item: &&WorkItem| is_subtask(item) && space_of(item) == self.space;
            let own = |item: &WorkItem| item.fields["parent"].clone();
            let first = group.items.first().filter(is_here).map(own);
            let id = first.as_ref().and_then(id_of);
            let is_same = |item: &WorkItem| is_here(&item) && id_of(&own(item)) == id;
            let first = first.filter(|_| group.items.iter().all(is_same));
            let field = field_for("parent", "Parent", FieldKind::Parent);
            row(field, first.unwrap_or_default(), &place, cx)
        });
        let mut old: Vec<StatusRef> = Vec::new();
        for item in &group.items {
            if let Some(status) = StatusRef::of(&item.fields["status"])
                && !form
                    .statuses
                    .iter()
                    .chain(&old)
                    .any(|it| it.id == status.id)
            {
                old.push(status);
            }
        }
        // When Jira doesn't tell them, it chooses itself.
        if form.statuses.is_empty() {
            old.clear();
        }
        group.statuses = old
            .into_iter()
            .map(|status| {
                let all = form.statuses.iter().map(|it| Named {
                    id: it.id.as_str().into(),
                    name: it.name.as_str().into(),
                });
                let kind = FieldKind::Choice(all.collect());
                let id = format!("status-{}", status.id);
                let field = field_for(&id, format!("Status instead of {}", status.name), kind);
                let now = instead(&status, &form.statuses);
                let now = now.map(|it| json!({"id": it.id, "name": it.name}));
                let row = row(field, now.unwrap_or_default(), &plain, cx);
                (status.id, row)
            })
            .collect();
        let mut fields: Vec<FormField> = Vec::new();
        for field in group.items.iter().flat_map(|item| missing(item, &form)) {
            if !fields.iter().any(|it| it.id == field.id) {
                fields.push(field);
            }
        }
        let (can, cannot): (Vec<_>, Vec<_>) = fields
            .into_iter()
            .partition(|field| can_fill(field, place.is_subtask));
        group.blocked = cannot.into_iter().map(|field| field.name).collect();
        let fields = can.into_iter();
        group.fields = fields
            .map(|field| row(field, Value::Null, &place, cx))
            .collect();
        group.lost = self.lost_by(group, &form, shell.read(cx), cx);
    }

    /// What these have and the new form doesn't.
    fn lost_by(&self, group: &Group, form: &Form, shell: &Shell, cx: &App) -> Vec<String> {
        let kind = group.kind.as_ref().map_or("", |it| &it.id);
        let new_edit = shell.form_of(&self.space, kind, Purpose::Edit);
        let mut takes = form.fields.clone();
        takes.extend(new_edit.iter().flat_map(|it| it.fields.clone()));
        let store = shell.copy.store.borrow();
        let shares = store.as_ref().and_then(|it| shares_parents(it).ok());
        let mut all: Vec<String> = Vec::new();
        for item in &group.items {
            let (space, was) = (space_of(item), kind_of(item));
            if space == self.space && was == kind {
                continue;
            }
            let own = self.forms.get(&(space.into(), was.into()));
            let mut own: Vec<FormField> = own.map(|it| it.fields.clone()).unwrap_or_default();
            // Only compared when both are here: a form for creating leaves some fields out.
            if new_edit.is_some()
                && let Some(edit) = shell.form_of(space, was, Purpose::Edit)
            {
                own.extend(edit.fields);
            }
            // Jira keeps the priority, also when the new form doesn't have it.
            own.retain(|it| it.id != "priority" || takes.iter().any(|new| new.id == it.id));
            let names = shell.board_area.read(cx).names();
            let mut names = lost(item, &own, &takes, names);
            let parent = item.fields["parent"]["key"].as_str();
            let level = self.levels.get(was).copied().unwrap_or(0);
            let keeps = level == group.level
                && shares
                    .as_ref()
                    .is_none_or(|shares| shares(space, &self.space));
            // A sub-task becomes one of its own, or gets another parent here.
            if let Some(parent) = parent.filter(|_| level >= 0 && !keeps) {
                names.push(format!("Parent {parent}"));
            }
            names.retain(|name| !all.contains(name));
            all.extend(names);
        }
        all
    }

    fn notes(&self, shell: &Shell, cx: &App) -> Vec<String> {
        let mut notes = Vec::new();
        let (mut along, mut stay, mut loose) = (0, 0, 0);
        let mut keys: Vec<&str> = Vec::new();
        let is_only = self.groups.iter().map(|it| it.items.len()).sum::<usize>() == 1;
        for group in &self.groups {
            for item in &group.items {
                let is_away = space_of(item) != self.space;
                if is_away {
                    along += shell.subtasks_of(item).len();
                }
                let children = shell.children_of(item, cx).len();
                match shell.level_of(item) == group.level {
                    true if is_away => stay += children,
                    true => {}
                    false => loose += children,
                }
                if children > 0 && !keys.contains(&&*item.space_key) {
                    keys.push(&item.space_key);
                }
            }
        }
        if along > 0 {
            notes.push(count(along, "sub-task moves along", "sub-tasks move along"));
            // Jira doesn't ask for it, and says nothing about it.
            notes.push("A sub-task with a status that isn't there gets the first one".into());
        }
        let its = |number: usize, one: &str, more: &str| match is_only {
            true => format!("Its {}", count(number, one, more)),
            false => count(number, one, more),
        };
        if stay > 0 {
            let place = keys.join(", ");
            let (one, more) = (
                format!("child item stays in {place}"),
                format!("child items stay in {place}"),
            );
            notes.push(its(stay, &one, &more));
        }
        if loose > 0 {
            let (one, more) = (
                "child item loses this parent",
                "child items lose this parent",
            );
            notes.push(its(loose, one, more));
        }
        notes
    }

    fn can_send(&self) -> bool {
        matches!(self.state, State::Ready) && self.blocked().is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        let rows = self.groups.iter().flat_map(Group::rows);
        if let Err(wrong) = answers(rows, cx) {
            return wrong.focus(window, cx);
        }
        let saved = self.shell.clone().update(cx, |shell, cx| {
            let steps = self.steps(shell, cx)?;
            if steps.is_empty() {
                return Err("Choose another space, work type or parent first".into());
            }
            let said = match steps.as_slice() {
                [_] => None,
                all => Some(format!("Moving {}", work_items(all.len()))),
            };
            shell.save_steps(steps, cx)?;
            if let Some(said) = said {
                shell.say(said, cx);
            }
            Ok::<_, String>(())
        });
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => {
                self.problem = Some(SharedString::from(reason));
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    /// A move for each work item that isn't there already.
    fn steps(&self, shell: &Shell, cx: &mut Context<Shell>) -> Result<Vec<Step>, String> {
        let space = shell.spaces().iter().find(|it| it.id == self.space);
        let space = space.ok_or("This space is gone, or you can't see it any more")?;
        let space = json!({"id": space.id, "key": space.json["key"], "name": space.name});
        let mut steps = Vec::new();
        for group in &self.groups {
            let Some(kind) = &group.kind else { continue };
            let form = self
                .forms
                .get(&(self.space.clone(), kind.id.to_string()))
                .ok_or("Jirst doesn't know this work type yet")?;
            let parent = group.parent.as_ref();
            let parent = parent.and_then(|it| chosen(&it.editor, cx)?.parse::<u64>().ok());
            let ids: Vec<u64> = group.items.iter().map(|item| item.id).collect();
            // As they are now, and not when this was opened.
            for item in shell.items(&ids, cx) {
                let now = id_of(&item.fields["parent"]).and_then(|it| it.parse().ok());
                let is_there = space_of(&item) == self.space
                    && kind_of(&item) == &*kind.id
                    && (group.level >= 0 || now == parent);
                if is_there {
                    continue;
                }
                if parent == Some(item.id) {
                    return Err(format!("{} can't be its own parent", item.key));
                }
                if group.level < 0
                    && (!shell.subtasks_of(&item).is_empty()
                        || !shell.children_of(&item, cx).is_empty())
                {
                    return Err(has_subtasks(&item.key));
                }
                let status = StatusRef::of(&item.fields["status"]);
                let status = status.filter(|status| {
                    let mut all = form.statuses.iter();
                    !form.statuses.is_empty() && !all.any(|it| it.id == status.id)
                });
                let mut statuses = Vec::new();
                if let Some(status) = status {
                    let row = group.statuses.iter().find(|(old, _)| *old == status.id);
                    let to = row.and_then(|(_, row)| chosen(&row.editor, cx));
                    let to = to.ok_or_else(|| {
                        let key = &item.key;
                        format!("{key} has another status now. Close this and move it again")
                    })?;
                    statuses.push((status.id, to));
                }
                let empty = missing(&item, form);
                let needs = |row: &&Row| empty.iter().any(|it| it.id == row.field.id);
                let fields = group.fields.iter().filter(needs).filter_map(|row| {
                    let value = row.editor.read(cx).value(cx).ok()?;
                    Some((row.field.id.clone(), value))
                });
                let to = MoveTo {
                    space: space.clone(),
                    work_type: shell.work_type_json(kind, cx),
                    parent,
                    statuses,
                    fields: fields.collect(),
                    task: None,
                };
                steps.push(Step {
                    item: item.id,
                    change: Change::Move(to),
                    after: Vec::new(),
                });
            }
        }
        Ok(steps)
    }

    fn blocked(&self) -> Vec<String> {
        let all = self.groups.iter().flat_map(|it| &it.blocked);
        let mut names: Vec<String> = all.cloned().collect();
        names.dedup();
        names
    }

    fn group(&self, group: &Group, is_only: bool, cx: &App) -> AnyElement {
        let kind = group.type_editor.clone().map(|editor| {
            let name = match is_only {
                true => "Work type".to_string(),
                false => format!("{} becomes", group.name),
            };
            form::field().label(name).required(true).child(editor)
        });
        let rows: Vec<AnyElement> = match self.state {
            State::Ready => group.rows().map(Row::render).collect(),
            _ => Vec::new(),
        };
        let title = (!is_only).then(|| {
            let text = format!("{}, {}", group.name, work_items(group.items.len()));
            div()
                .id(SharedString::from(format!("group-{}", group.name)))
                .role(Role::Heading)
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        });
        let lost = (matches!(self.state, State::Ready) && !group.lost.is_empty()).then(|| {
            let id = format!("lost-{}", group.name);
            let text = format!(
                "These aren't there, so they can get lost: {}",
                group.lost.join(", ")
            );
            let icon = Icon::new(IconName::TriangleAlert).size_3p5();
            h_flex()
                .gap_2()
                .items_start()
                .text_color(cx.roles().warning)
                .child(icon.flex_shrink_0().mt(px(3.)))
                .child(div().min_w_0().child(said(id, text)))
        });
        v_flex()
            .gap_3()
            .children(title)
            .child(form::v_form().children(kind))
            .children(rows)
            .children(lost)
            .into_any_element()
    }
}

impl Render for MoveDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = self.space_editor.clone().map(|editor| {
            let field = form::field().label("Space").required(true).child(editor);
            form::v_form().child(field)
        });
        let is_only = self.groups.len() == 1;
        let groups = self.groups.iter().map(|it| self.group(it, is_only, cx));
        let groups: Vec<_> = groups.collect();
        let blocked = self.blocked();
        let is_ready = matches!(self.state, State::Ready);
        let state = match &self.state {
            State::Asking => Some(note("Asking Jira…", cx)),
            State::Failed(text) => {
                let line = problem(text.clone(), cx).id("failed").role(Role::Alert);
                let line = line.aria_label(text.clone()).test_support();
                Some(line.into_any_element())
            }
            State::Ready if !blocked.is_empty() => {
                let text = format!("Jirst can't fill in {} yet", quoted(&blocked));
                Some(note(text, cx))
            }
            State::Ready => None,
        };
        let notes = self.notes.iter().enumerate().filter(|_| is_ready);
        let notes: Vec<_> = notes
            .map(|(at, text)| said(format!("note-{at}"), text.clone()))
            .collect();
        let again = matches!(self.state, State::Failed(_)).then(|| {
            Button::new("ask-again")
                .label("Try again")
                .on_click(cx.listener(|this, _, window, cx| {
                    // This button goes away while Jira is asked.
                    this.cancel.focus(window, cx);
                    this.load(window, cx);
                }))
                .into_any_element()
        });
        let only = match self.groups.as_slice() {
            [group] if group.items.len() == 1 => Some(group.items[0].id),
            _ => None,
        };
        let shell = self.shell.upgrade();
        let url = shell.zip(only.filter(|_| !blocked.is_empty()));
        let in_browser = url.map(|(shell, item)| {
            let url = move_url(&shell.read(cx).session().credentials.site, item);
            let link = web_link("move-in-browser", "Move in browser", url);
            h_flex().child(link).into_any_element()
        });
        let send = Button::new("send-move").primary().label(self.verb);
        let send = send.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let send = self.can_send().then(|| send.into_any_element());
        let content = v_flex()
            .id("move-fields")
            .max_h(window.viewport_size().height * 0.55)
            .gap_4()
            // Room for the focus rings, which would be cut off.
            .p_1()
            .children(space)
            .children(groups)
            .children(state)
            .overflow_y_scrollbar();
        v_flex()
            .gap_4()
            .child(div().m_neg_1().child(content))
            // Below what scrolls, so nobody misses them.
            .when(!notes.is_empty(), |all| {
                all.child(v_flex().gap_2().children(notes))
            })
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx).id("problem");
                line.role(Role::Alert).aria_label(text).test_support()
            }))
            .child(buttons_now(&self.cancel, [again, in_browser, send]))
    }
}
