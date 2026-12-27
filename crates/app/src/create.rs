//! The dialog for a new work item. It can be put away in a bar at the bottom, and what is in it
//! stays, also after a restart.

pub(crate) mod dock;
#[cfg(test)]
pub(crate) mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    App, Context, DragMoveEvent, Entity, EntityId, ExternalPaths, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyBinding, KeyBindingContextPredicate, Pixels, Render, Role,
    ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window, actions,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        checkbox::Checkbox,
        dialog::{DialogButtonProps, DialogEntrance},
        form, h_flex,
        popover::Popover,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField, Questions},
    edits::{
        Change, Edit, EditError, EditState, NewItem, Place, StatusRef, Step, is_new, new_id,
        new_key,
    },
    facts::Named,
    forms::{Form, Purpose},
    model::{RefKind, Reference, WorkItem},
    site::SiteUrl,
    store::Store,
    wiki::jira::FromPage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    board::{BoardArea, card::shown_key},
    edit::{ask, attach::add_change, comment::DISCARD, note, why},
    editor::{RichTextEvent, clipboard},
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, can_edit, text::LONGEST},
    message::Notification,
    new_files,
    panel::attachments::{preview, size_text},
    shell::Shell,
    shortcuts::PasteFiles,
    theme::{ActiveRoles, dim},
    ui::{name as cut_off, problem, time_until_drawn, web_link},
    wiki::make_item::Origin,
};

/// What is in the dialog while it isn't created, as [`Draft`].
const DRAFT: &str = "app.create";
/// Whether the dialog has every field.
const ALL_FIELDS: &str = "app.create_all";
/// The optional fields that a form has until someone chooses others.
const USUAL: &[&str] = &["assignee", "priority", "labels", "parent"];
/// Someone who types doesn't write to the disk with every key.
const PAUSE: Duration = Duration::from_millis(500);
/// How many characters of a summary a message or the bar has.
const SHORT: usize = 60;

actions!(
    create,
    [
        /// Saves a form, from any of its fields.
        Send,
        /// Out of an internal note. Tab would indent it otherwise.
        LeaveNote,
        /// The same with Shift+Tab.
        LeaveNoteBack
    ]
);

pub fn init(cx: &mut App) {
    // `load` knows that `secondary` is Cmd on a Mac.
    let bind = |keys, action, form| {
        let form = KeyBindingContextPredicate::parse(form).ok().map(Rc::new);
        KeyBinding::load(keys, action, form, false, None, cx).expect("a key of ours")
    };
    let forms = [
        "CreateForm",
        "LogTime",
        "NoteField",
        "ShareForm",
        "SplitForm",
        "WaitingDialog",
    ];
    let mut keys: Vec<_> = forms
        .map(|form| bind("secondary-enter", Box::new(Send), form))
        .into();
    keys.push(bind("secondary-v", Box::new(PasteFiles), "CreateForm"));
    cx.bind_keys(keys);
    let note = Some("NoteField > Input");
    cx.bind_keys([
        KeyBinding::new("tab", LeaveNote, note),
        KeyBinding::new("shift-tab", LeaveNoteBack, note),
    ]);
}

pub(crate) fn last_type(space: &str) -> String {
    format!("app.create_type.{space}")
}

fn chosen_fields(space: &str, work_type: &str) -> String {
    format!("app.create_fields.{space}.{work_type}")
}

/// What a new work item starts with. The values are as Jira gives them.
#[derive(Default)]
pub struct Start {
    /// The id. Without it the space of the parent, or that of the open board.
    pub space: Option<String>,
    /// The id. Without it the one that was used last there.
    pub work_type: Option<String>,
    pub fields: Map<String, Value>,
    /// The status it has to get.
    pub status: Option<StatusRef>,
    /// What follows for each one that is made. There, 0 stands for the new one, and `after` counts
    /// among these.
    pub then: Vec<Step>,
    /// The name of the column of the open board that someone makes it in.
    pub column: Option<String>,
    /// The id of the board, when it has a place on the backlog of that.
    pub backlog: Option<String>,
    /// The words of a page that it is made from. It never goes into a plan.
    pub page: Option<Origin>,
}

/// What is filled in, in a way that can be stored.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Draft {
    space: String,
    work_type: String,
    /// Also what doesn't fit the form that is open now.
    // ponytail: a number or a date that isn't right yet is lost when Jirst restarts.
    fields: Map<String, Value>,
    status: Option<StatusRef>,
    then: Vec<Step>,
    column: Option<String>,
    #[serde(default)]
    backlog: Option<String>,
    /// The new work item that Jira refused, when this changes it.
    item: Option<u64>,
    /// Why it did.
    reason: Option<String>,
    another: bool,
    /// The ids of the files that go along. Those of a new work item that Jira refused are in line
    /// already, and have the id of an attachment that waits.
    #[serde(default)]
    files: Vec<String>,
    /// The id of the plan that it goes into, instead of Jira.
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    page: Option<Origin>,
}

enum State {
    Asking,
    /// Why there is no form, and whether trying again can help.
    Failed(SharedString, bool),
    Ready,
}

struct Row {
    field: FormField,
    editor: Entity<FieldEditor>,
    /// What the draft had when this editor opened.
    was: Option<Value>,
}

/// The form of a space and work type, as it is here or as Jira gave it.
struct Found {
    types: Vec<Named>,
    /// Without one, nobody can create anything there.
    form: Option<(Named, Form)>,
}

pub struct CreateForm {
    shell: WeakEntity<Shell>,
    draft: Draft,
    /// What nobody filled in themselves.
    start: Map<String, Value>,
    start_files: Vec<String>,
    start_page: Option<Origin>,
    /// While someone drags files over the window, whether they are over the dialog.
    files_over: Option<bool>,
    /// Or else it's in the bar.
    pub(crate) is_open: bool,
    /// It was put away with the mouse, so the bar comes in with a movement.
    slides: bool,
    state: State,
    space: Option<Entity<FieldEditor>>,
    work_type: Option<Entity<FieldEditor>>,
    /// Those of the space in the draft.
    types: Vec<Named>,
    form: Option<Form>,
    rows: Vec<Row>,
    /// The space and work type that they are for.
    rows_of: (String, String),
    /// Required fields that Jirst can't fill in.
    blocked: Vec<String>,
    /// What someone filled in that this form doesn't take.
    misfits: Vec<String>,
    all_fields: bool,
    chosen: HashSet<String>,
    is_configuring: bool,
    /// What isn't about one field.
    problem: Option<SharedString>,
    /// The one that was made just now, with "Create another".
    made: Option<SharedString>,
    /// The keyboard goes to the summary once that is there.
    wants_summary: bool,
    /// The field that has to come into view when it is drawn.
    reveal: Rc<Cell<Option<EntityId>>>,
    scroll: ScrollHandle,
    /// How high the fields were, so the dialog doesn't shrink while Jira is asked.
    height: Rc<Cell<Pixels>>,
    focus: FocusHandle,
    _asking: Task<()>,
    _saving: Task<()>,
    _choosing: Vec<Subscription>,
    _typing: Vec<Subscription>,
}

pub(crate) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(all) => all.is_empty(),
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

pub(crate) fn id_of(value: &Value) -> Option<String> {
    match &value["id"] {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// Whether everything in a value can still be chosen. A level is that of a work type.
pub(crate) fn fits(kind: &FieldKind, value: &Value) -> bool {
    if is_empty(value) {
        return true;
    }
    let all_in = |all: &[Named]| {
        let values = match value {
            Value::Array(values) => values,
            one => std::slice::from_ref(one),
        };
        let mut ids = values.iter().filter_map(id_of);
        ids.all(|id| all.iter().any(|it| *it.id == *id))
    };
    match kind {
        FieldKind::Choice(all)
        | FieldKind::Choices(all)
        | FieldKind::Versions(all)
        | FieldKind::Components(all)
        | FieldKind::Security(all) => all_in(all),
        FieldKind::Cascade(all) => {
            let id = id_of(value);
            all.iter().any(|(it, _)| Some(&*it.id) == id.as_deref())
        }
        _ => true,
    }
}

/// What the dialog has a place of its own for, or can't have.
pub(crate) fn is_apart(field: &FormField) -> bool {
    matches!(
        &*field.id,
        "project" | "issuetype" | "attachment" | "issuelinks"
    )
}

/// The status that a new work item gets by itself, as far as anyone can see.
pub(crate) fn first_status(statuses: &[StatusRef]) -> Option<&StatusRef> {
    let is_new = |it: &&StatusRef| it.json["statusCategory"]["key"] == "new";
    statuses.iter().find(is_new).or(statuses.first())
}

/// The fields of a work item that this form has too, for a linked work item, a child or a clone.
pub fn copy_fields(from: &WorkItem, form: &Form) -> Map<String, Value> {
    let fields = form.fields.iter().filter(|it| !is_apart(it));
    let fields = fields.filter_map(|field| {
        let mut value = from.fields[&field.id].clone();
        if field.kind == FieldKind::Sprint
            && let Value::Array(all) = &mut value
        {
            all.retain(|it| it["state"] != "closed");
        }
        (!is_empty(&value) && fits(&field.kind, &value)).then(|| (field.id.clone(), value))
    });
    fields.collect()
}

/// The create form of a space and work type, when all of it is here. Both are ids.
pub(crate) fn form_here(store: &Store, space: &str, work_type: &str) -> Option<Form> {
    let form = store.form(space, work_type, Purpose::Create).ok()??;
    (!form.statuses.is_empty()).then_some(form)
}

/// The same, as Jira gives it now.
pub(crate) fn form_in_jira(
    jira: &dyn Questions,
    space: &str,
    work_type: &str,
) -> Result<Form, ApiError> {
    let fields = jira.create_form(space, work_type)?;
    let mut statuses = jira.statuses(space)?.into_iter();
    let statuses = statuses.find(|(it, _)| *it.id == *work_type);
    Ok(Form {
        fields,
        statuses: statuses.map(|it| it.1).unwrap_or_default(),
        at: Utc::now(),
    })
}

/// At most [`SHORT`] characters.
fn shortened(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(SHORT) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

/// Where Jira creates a work item itself.
fn in_browser(site: &SiteUrl, space: &str, work_type: &str) -> String {
    format!("{site}/secure/CreateIssueDetails!init.jspa?pid={space}&issuetype={work_type}")
}

/// Marks the message about a new work item, by its temporary id.
struct CreatedNote;

impl Shell {
    /// Spaces that are here and where this person may create something, as far as we know.
    pub(crate) fn spaces_to_create(&self) -> Vec<Reference> {
        let store = self.copy.store.borrow();
        let may = |space: &Reference| {
            let may = store.as_ref().and_then(|it| it.may(&space.id).ok()?);
            may.is_none_or(|may| may.create)
        };
        self.copied_spaces().filter(|it| may(it)).cloned().collect()
    }

    /// Opens the dialog, or the one in the bar: there is one at a time. `false` when what it had
    /// to start with isn't in it.
    pub fn create(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) -> bool {
        time_until_drawn("create", window);
        if let Some(form) = self.creating.clone() {
            self.open_create(&form, window, cx);
            return false;
        }
        let spaces = self.spaces_to_create();
        let is_there = |id: &String| spaces.iter().any(|it| it.id == *id);
        let of_parent = || {
            let parent = start.fields.get("parent").and_then(id_of)?;
            let parent = self.item(parent.parse().ok()?)?;
            parent.fields["project"]["id"].as_str().map(String::from)
        };
        let wanted = start.space.clone().or_else(of_parent);
        let of_plan = || self.screens.plan()?.read(cx).spaces.first().cloned();
        let wanted = wanted.or_else(|| self.space_of_board()).or_else(of_plan);
        let wanted = wanted.filter(is_there);
        let Some(space) = wanted.or_else(|| Some(spaces.first()?.id.clone())) else {
            self.say(
                "There is no space where you can create work items".into(),
                cx,
            );
            return false;
        };
        let draft = Draft {
            space,
            work_type: start.work_type.unwrap_or_default(),
            fields: start.fields.clone(),
            status: start.status,
            then: start.then,
            column: start.column,
            backlog: start.backlog,
            // The page is for everyone, and a plan only for this person.
            plan: self.plan_now().filter(|_| start.page.is_none()),
            page: start.page,
            ..Draft::default()
        };
        self.start_create(draft, start.fields, window, cx);
        true
    }

    fn start_create(
        &mut self,
        draft: Draft,
        start: Map<String, Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        let files = draft.files.clone();
        let form = cx.new(|cx| CreateForm::new(shell, draft, start, cx));
        form.update(cx, |form, _| form.start_files = files);
        self.creating = Some(form.clone());
        self.open_create(&form, window, cx);
    }

    /// Opens a new work item that Jira refused, to change it.
    pub(crate) fn change_refused(
        &mut self,
        edit: &Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self.creating.clone() {
            // The one in the bar can be this one.
            if form.read(cx).draft.item != Some(edit.item) {
                self.say("Finish or discard this new work item first".into(), cx);
            }
            return self.open_create(&form, window, cx);
        }
        let new = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|it| it.new_item(edit.item).ok()?)
        };
        let Some(new) = new else { return };
        let reason = match &edit.state {
            EditState::Refused { reason } => Some(reason.clone()),
            _ => None,
        };
        let draft = Draft {
            space: id_of(&new.space).unwrap_or_default(),
            work_type: id_of(&new.work_type).unwrap_or_default(),
            fields: new.fields.clone(),
            status: new.chosen.then_some(new.status),
            item: Some(edit.item),
            reason,
            files: self
                .files_of_new(edit.item)
                .into_iter()
                .map(|it| it.0)
                .collect(),
            ..Draft::default()
        };
        self.start_create(draft, new.fields, window, cx);
    }

    fn open_create(
        &mut self,
        form: &Entity<CreateForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if form.read(cx).is_open {
            return;
        }
        crate::ui::time_drawn("create dialog", window);
        form.update(cx, |form, _| form.is_open = true);
        let view = form.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (sending, leaving) = (view.clone(), view.clone());
            let is_change = view.read(cx).draft.item.is_some();
            dialog
                .bg(cx.roles().menu)
                .title(match is_change {
                    true => "Change new work item",
                    false => "Create work item",
                })
                .w(px(640.))
                .close_button(false)
                .entrance(DialogEntrance::None)
                .on_ok(move |_, window, cx| {
                    sending.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when it is saved.
                    false
                })
                // Escape and a click next to it.
                .on_cancel(move |_, window, cx| {
                    leaving.update(cx, |form, cx| form.put_away(false, window, cx));
                    true
                })
                .child(view.clone())
        });
        let form = form.clone();
        // It reads the shell, which is busy now.
        window.defer(cx, move |window, cx| {
            form.update(cx, |form, cx| {
                form.wants_summary = true;
                form.load(window, cx);
            });
        });
        cx.notify();
    }

    /// Puts what was in the bar back there, when Jirst starts.
    pub(crate) fn restore_create(&mut self, cx: &mut Context<Self>) {
        let json = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|it| it.setting(DRAFT).ok()?)
        };
        let draft = json.and_then(|json| serde_json::from_str::<Draft>(&json).ok());
        if let Some(draft) = draft {
            let shell = cx.weak_entity();
            let form = cx.new(|cx| CreateForm::new(shell, draft, Map::new(), cx));
            self.creating = Some(form);
        }
    }

    /// What someone was still typing.
    pub(crate) fn save_create(&self, cx: &mut App) {
        if let Some(form) = &self.creating {
            let json = form.update(cx, |form, cx| {
                form.collect(cx);
                form.is_worth_keeping().then(|| form.json())
            });
            if let Some(json) = json
                && let Some(store) = self.copy.store.borrow_mut().as_mut()
            {
                // There is no window left to say that it failed.
                let _ = store.set_setting(DRAFT, &json);
            }
        }
    }

    /// The dialog is done, and nothing of it stays.
    fn forget_create(&mut self, cx: &mut Context<Self>) {
        self.creating = None;
        self.set(DRAFT, "", cx);
    }

    /// Takes away what someone filled in, after asking.
    fn ask_forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.creating else { return };
        let form = form.read(cx);
        let summary = shortened(&form.summary(cx));
        // The work item itself stays among the pending edits.
        let (title, text) = match form.draft.item {
            Some(_) => (
                "Discard your changes?",
                format!("\"{summary}\" stays as it was, and Jira still doesn't have it."),
            ),
            None => ("Discard this new work item?", summary),
        };
        let shell = cx.weak_entity();
        let is_above = window.has_active_dialog(cx);
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let shell = shell.clone();
            dialog
                .bg(cx.roles().menu)
                .when(is_above, |it| it.shadow(dim(cx)))
                .title(title)
                .entrance(DialogEntrance::None)
                .when(!text.is_empty(), |it| it.description(text.clone()))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(DISCARD.0)
                        // Minimized, there is nothing open to edit.
                        .cancel_text(if is_above { DISCARD.1 } else { "Keep it" })
                        .ok_variant(ButtonVariant::Danger),
                )
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    window.close_all_dialogs(cx);
                    let _ = shell.update(cx, |shell, cx| shell.forget_create(cx));
                    false
                })
        });
    }

    /// Saves a new work item with what follows it, shows it and has sync send it. In a plan it
    /// goes into that.
    pub(crate) fn add_new(
        &mut self,
        id: u64,
        new: NewItem,
        then: Vec<Step>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.add_new_to(self.plan_now(), id, new, then, cx)
    }

    /// The same for this plan, or for Jira.
    fn add_new_to(
        &mut self,
        plan: Option<String>,
        id: u64,
        new: NewItem,
        then: Vec<Step>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.add_all_new(plan, vec![(id, new)], &then, cx)
    }

    /// Several, all or none. What follows goes for each.
    fn add_all_new(
        &mut self,
        plan: Option<String>,
        new: Vec<(u64, NewItem)>,
        then: &[Step],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut steps = Vec::new();
        for (id, new) in new {
            // Jira would refuse it later, when what follows it waits for it.
            let summary = new.fields.get("summary").and_then(Value::as_str);
            if summary.is_some_and(|it| it.chars().count() > LONGEST) {
                return Err(format!("a summary has at most {LONGEST} characters"));
            }
            let at = steps.len();
            steps.push(Step {
                item: id,
                change: Change::Create(new),
                after: Vec::new(),
            });
            steps.extend(then.iter().map(|step| for_new(step.clone(), id, at)));
        }
        if let Some(plan) = plan {
            return self.steps_to(&plan, steps, cx);
        }
        let others: HashSet<u64> = steps.iter().map(|it| it.item).collect();
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store
                .add_chain(steps, Utc::now())
                .map_err(|error| error.to_string()),
            None => Err("Jirst is closing".into()),
        };
        saved?;
        for item in others {
            self.edited(item, None, cx);
        }
        Ok(())
    }

    /// A work type as a work item has it.
    pub(crate) fn work_type_json(&self, kind: &Named, cx: &App) -> Value {
        let names = self.board_area.read(cx).names();
        let known = names.and_then(|it| it.work_type(&kind.id));
        let is_subtask = known.is_some_and(|it| it.is_subtask);
        json!({"id": &*kind.id, "name": &*kind.name, "subtask": is_subtask})
    }

    /// The next new one starts with this work type. Not after a sub-task, because most places
    /// can't make one of those.
    pub(crate) fn used_type(&mut self, space: &str, kind: &Named, cx: &mut Context<Self>) {
        if self.work_type_json(kind, cx)["subtask"] == false {
            self.set(&last_type(space), &kind.id, cx);
        }
    }

    /// Where the fields of a work item are that isn't there yet. Both are ids.
    pub(crate) fn form_place(&self, space: &str, work_type: &str, cx: &App) -> Option<FieldPlace> {
        let space = self.spaces().iter().find(|it| it.id == space)?;
        let about = FormOf {
            space: space.id.clone(),
            space_key: space.json["key"].as_str().unwrap_or_default().into(),
            work_type: work_type.into(),
        };
        let known = Known {
            copy: &self.copy,
            board_area: &self.board_area,
            me: self.me(),
            questions: self.editing.questions.clone(),
        };
        Some(FieldPlace {
            help: Rc::new(Help::read(known, &about, Rc::default(), cx)),
            is_subtask: about.is_subtask(self.board_area.read(cx)),
            space: about.space,
            space_key: about.space_key,
            item: None,
            in_panel: false,
            estimate_of: None,
        })
    }

    /// The fact that a card isn't on the open board. `None` when it is.
    pub(crate) fn not_on_board(&self, item: u64, cx: &App) -> Option<String> {
        let area = self.board_area.read(cx);
        let why = match area.is_filtered() {
            true => "Your filters on this board hide it",
            false => "The filter of this board leaves it out",
        };
        (area.has_cards() && !area.has_card(item)).then(|| why.into())
    }

    /// What to say about a new work item that isn't in the column where someone made it.
    pub(crate) fn not_where_made(&self, item: u64, column: &str, cx: &App) -> Option<String> {
        if let Some(why) = self.not_on_board(item, cx) {
            return Some(why);
        }
        let item = self.item(item)?;
        let status = StatusRef::of(&item.fields["status"])?;
        let now = self.board_area.read(cx).column_of(&status.id);
        let now = now.unwrap_or(status.name.into());
        let kind = item.fields["issuetype"]["name"].as_str()?;
        let text = format!("It is in {now}. A new {kind} can't go to {column} right away");
        (*now != *column).then_some(text)
    }

    /// What to say about one from the dialog that isn't where that would put it.
    fn not_in_place(
        &self,
        item: u64,
        column: Option<&str>,
        backlog: Option<&str>,
        cx: &App,
    ) -> Option<String> {
        if let Some(column) = column {
            return self.not_where_made(item, column, cx);
        }
        let area = self.board_area.read(cx);
        // Someone can have gone elsewhere while the dialog was in the bar.
        if !self.screens.is_backlog() || !area.has_open(backlog?) || area.page().is_none() {
            return None;
        }
        // An epic is no row, and there it says nothing about the filters.
        let known = self.item(item)?;
        let kind = known.fields["issuetype"]["id"].as_str()?;
        if area.names()?.work_type(kind).is_some_and(|it| it.is_epic) {
            return None;
        }
        // Someone can have chosen another sprint, so every list is fine.
        let is_gone = area.list_of(item).is_none();
        let why = is_gone.then(|| self.not_on_board(item, cx));
        why.map(|why| why.unwrap_or("It isn't on this page".into()))
    }

    /// Says that a new work item is there. `more` is something to know about it.
    pub(crate) fn say_created(&self, id: u64, more: Option<String>, cx: &mut Context<Self>) {
        let Some(item) = self.item(id) else { return };
        let summary = item.fields["summary"].as_str().unwrap_or_default();
        let (shell, summary) = (cx.weak_entity(), SharedString::from(shortened(summary)));
        let title = {
            let shell = shell.clone();
            // Jira can have given it a key while this was on the screen.
            move |cx: &App| {
                let key = shell.upgrade().map(|it| it.read(cx).key_now(id));
                let key = shown_key(key.as_deref().unwrap_or_default());
                format!("Created {key} {summary}")
            }
        };
        let (heard, about) = (title.clone(), more.clone());
        let heard = move |cx: &App| match &about {
            Some(about) => format!("{}. {about}", heard(cx)),
            None => heard(cx),
        };
        let note = Notification::done(heard, move |_, _, cx| {
            let shell = shell.clone();
            let open = Button::new("open-item")
                .small()
                .label("Open")
                .on_click(cx.listener(move |note, _, window, cx| {
                    note.dismiss(window, cx);
                    let _ = shell.update(cx, |shell, cx| {
                        let (id, key) = (shell.id_now(id), shell.key_now(id));
                        shell.open_edited(id, &key, window, cx);
                    });
                }));
            v_flex()
                .id("created")
                .test_support()
                .gap_2()
                .items_start()
                .child(title(cx))
                .children(more.clone().map(|more| {
                    let line = div().text_sm().text_color(cx.roles().text_muted);
                    line.child(more)
                }))
                .child(open)
                .into_any_element()
        })
        .id1::<CreatedNote>(("created", id));
        self.notify(note, cx);
    }

    /// The fields a board's sprint needs, and those that Jira doesn't take while it creates this,
    /// so they follow. Only a sprint, because nobody can fill in another field that isn't there.
    pub(crate) fn sprint_after(
        &self,
        fields: &Map<String, Value>,
        form: &Form,
        cx: &App,
    ) -> Option<Step> {
        let area = self.board_area.read(cx);
        let field = area.names()?.sprint_field()?;
        let is_here = form.fields.iter().any(|it| it.id == field);
        let sprint = fields.get(field).filter(|it| !is_here && !is_empty(it))?;
        Some(Step {
            item: 0,
            change: Change::Field {
                field: field.into(),
                name: "Sprint".into(),
                from: Value::Null,
                to: sprint.clone(),
            },
            after: Vec::new(),
        })
    }
}

/// A step of [`Start::then`] for this new work item, behind the one that creates it, which is at
/// this place.
fn for_new(step: Step, id: u64, place: usize) -> Step {
    let mut change = step.change;
    match &mut change {
        Change::Link { other, .. } | Change::Unlink { other, .. } if other.id == 0 => {
            other.id = id;
            other.shown["id"] = json!(id.to_string());
            other.shown["key"] = json!(new_key(id));
        }
        Change::Field { field, to, .. }
            if field == "parent" && id_of(to).as_deref() == Some("0") =>
        {
            to["id"] = json!(id.to_string());
            to["key"] = json!(new_key(id));
        }
        _ => {}
    }
    Step {
        item: if step.item == 0 { id } else { step.item },
        change,
        after: step.after.iter().map(|at| at + place + 1).collect(),
    }
}

impl CreateForm {
    fn new(
        shell: WeakEntity<Shell>,
        draft: Draft,
        start: Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> CreateForm {
        CreateForm {
            shell,
            start_page: draft.page.clone(),
            draft,
            start,
            start_files: Vec::new(),
            files_over: None,
            is_open: false,
            slides: false,
            state: State::Asking,
            space: None,
            work_type: None,
            types: Vec::new(),
            form: None,
            rows: Vec::new(),
            rows_of: Default::default(),
            blocked: Vec::new(),
            misfits: Vec::new(),
            all_fields: false,
            chosen: HashSet::new(),
            is_configuring: false,
            problem: None,
            made: None,
            wants_summary: false,
            reveal: Rc::default(),
            scroll: ScrollHandle::new(),
            height: Rc::default(),
            focus: cx.focus_handle(),
            _asking: Task::ready(()),
            _saving: Task::ready(()),
            _choosing: Vec::new(),
            _typing: Vec::new(),
        }
    }

    /// What is in the field now.
    pub(crate) fn summary(&self, cx: &App) -> String {
        let row = self.rows.iter().find(|row| row.field.id == "summary");
        let value = match row {
            Some(row) => row.editor.read(cx).value(cx).unwrap_or_default(),
            None => self
                .draft
                .fields
                .get("summary")
                .cloned()
                .unwrap_or_default(),
        };
        value.as_str().unwrap_or_default().trim().into()
    }

    pub(crate) fn json(&self) -> String {
        // It holds only what came out of JSON.
        serde_json::to_string(&self.draft).unwrap_or_default()
    }

    /// Takes what is typed into the draft.
    fn collect(&mut self, cx: &App) {
        for row in &self.rows {
            let editor = row.editor.read(cx);
            let now = match editor.is_changed(cx) {
                true => editor.value(cx).ok(),
                false => row.was.clone(),
            };
            match now {
                Some(value) => drop(self.draft.fields.insert(row.field.id.clone(), value)),
                None => drop(self.draft.fields.remove(&row.field.id)),
            }
        }
    }

    /// After [`CreateForm::collect`].
    fn is_worth_keeping(&self) -> bool {
        !self.is_open || self.is_other()
    }

    /// Someone changed something, also the ticks of the rows of a page.
    fn is_other(&self) -> bool {
        self.draft.fields != self.start
            || self.draft.files != self.start_files
            || self.draft.page != self.start_page
    }

    fn is_filled_in(&self, cx: &App) -> bool {
        let mut rows = self.rows.iter();
        self.is_other() || rows.any(|row| row.editor.read(cx).is_changed(cx))
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self._saving = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| this.save(cx));
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.collect(cx);
        let json = match self.is_worth_keeping() {
            true => self.json(),
            false => String::new(),
        };
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.set(DRAFT, &json, cx));
    }

    /// Puts it in the bar, or closes it when there is nothing to keep. `always` when someone asked
    /// for the bar.
    fn put_away(&mut self, always: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_configuring = false;
        self.is_open = false;
        self._saving = Task::ready(());
        if !always && !self.is_filled_in(cx) {
            let _ = self.shell.update(cx, |shell, cx| shell.forget_create(cx));
            return;
        }
        self.slides = !window.last_input_was_keyboard();
        self.save(cx);
        cx.notify();
    }

    fn setting(&self, name: &str, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let store = shell.read(cx).copy.store.borrow();
        store.as_ref()?.setting(name).ok()?
    }

    /// Reads the form of the space and work type in the draft, or has Jira give it.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.collect(cx);
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        let space = self.draft.space.clone();
        let types = {
            let store = shell.copy.store.borrow();
            store.as_ref().and_then(|it| it.create_types(&space).ok()?)
        };
        // Every team-managed space has its own "Task".
        let same = self.types.iter().find(|it| *it.id == self.draft.work_type);
        let same = same.map(|it| it.name.clone());
        let last = self.setting(&last_type(&space), cx);
        let wanted = self.draft.work_type.clone();
        // Epics and sub-tasks. Jira can have those first.
        let others: HashSet<String> = {
            let store = shell.copy.store.borrow();
            let all = store
                .as_ref()
                .and_then(|it| it.references(RefKind::WorkType).ok());
            let all = all.unwrap_or_default().into_iter();
            let all = all.filter(|it| it.json["hierarchyLevel"].as_i64().unwrap_or(0) != 0);
            all.map(|it| it.id).collect()
        };
        let choose = move |types: &[Named]| -> Option<Named> {
            let by_id = |id: &str| types.iter().find(|it| *it.id == *id);
            let by_name = |name: &str| types.iter().find(|it| *it.name == *name);
            let found = by_id(&wanted)
                .or_else(|| by_name(same.as_deref()?))
                .or_else(|| by_id(last.as_deref()?))
                .or_else(|| types.iter().find(|it| !others.contains(&*it.id)));
            found.or(types.first()).cloned()
        };
        let here = types.as_ref().and_then(|types| {
            let Some(kind) = choose(types) else {
                return Some(None);
            };
            let store = shell.copy.store.borrow();
            let form = form_here(store.as_ref()?, &space, &kind.id)?;
            Some(Some((kind, form)))
        });
        if let Some((types, form)) = types.clone().zip(here) {
            return self.show(Found { types, form }, window, cx);
        }
        let asking = ask(
            shell.editing.questions.clone(),
            move |jira| {
                let types = match types {
                    Some(types) => types,
                    None => jira.work_types(&space)?,
                };
                let Some(kind) = choose(&types) else {
                    return Ok(Found { types, form: None });
                };
                let form = form_in_jira(jira, &space, &kind.id)?;
                let form = Some((kind, form));
                Ok(Found { types, form })
            },
            cx,
        );
        self.state = State::Asking;
        self.show_selectors(window, cx);
        // Otherwise it goes to what is below: "Create another".
        if let Some(space) = self.space.as_ref().filter(|_| self.wants_summary) {
            space.focus_handle(cx).focus(window, cx);
        }
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(found) => this.show(found, window, cx),
                Err(error) => {
                    let text = match error {
                        ApiError::Offline => {
                            "Jirst doesn't know the fields of this space yet, and there's no \
                             connection"
                                .into()
                        }
                        error => why(&error),
                    };
                    this.state = State::Failed(text.into(), true);
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    fn show(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        self.types = found.types;
        let Some((kind, form)) = found.form else {
            self.rows.clear();
            self.state = State::Failed("You can't create work items in this space".into(), false);
            return self.show_selectors(window, cx);
        };
        self.draft.work_type = kind.id.to_string();
        self.form = Some(form);
        self.all_fields = self.setting(ALL_FIELDS, cx).as_deref() == Some("true");
        let chosen = self.setting(&chosen_fields(&self.draft.space, &kind.id), cx);
        let chosen = chosen.and_then(|json| serde_json::from_str(&json).ok());
        self.chosen = chosen.unwrap_or_else(|| USUAL.iter().map(|it| it.to_string()).collect());
        self.state = State::Ready;
        self.show_selectors(window, cx);
        self.show_rows(window, cx);
    }

    /// Where its fields are, with what the local copy knows about them.
    fn place(&self, cx: &App) -> Option<FieldPlace> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        shell.form_place(&self.draft.space, &self.draft.work_type, cx)
    }

    /// The lists of spaces and work types. One that shows the right thing stays, because the
    /// keyboard can be on it.
    fn show_selectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shell), Some(place)) = (self.shell.upgrade(), self.place(cx)) else {
            return;
        };
        // Without priorities: the id of a space can be that of a priority too.
        let place = FieldPlace {
            help: Rc::new(Help {
                work_types: place.help.work_types.clone(),
                ..Help::default()
            }),
            ..place
        };
        let field = |id: &str, name: &str, kind| FormField {
            id: id.into(),
            name: name.into(),
            required: true,
            kind,
            default: None,
            operations: Vec::new(),
        };
        let now_in = |editor: &Option<Entity<FieldEditor>>, cx: &App| {
            let editor = editor.as_ref()?.read(cx);
            id_of(&editor.value(cx).ok()?)
        };
        if now_in(&self.space, cx).as_deref() != Some(&self.draft.space) {
            let spaces = shell.read(cx).spaces_to_create();
            let named = |it: &Reference| Named {
                id: it.id.as_str().into(),
                name: it.name.as_str().into(),
            };
            let all: Vec<Named> = spaces.iter().map(named).collect();
            let now = all.iter().find(|it| *it.id == *self.draft.space);
            let now = now.map_or(Value::Null, |it| json!({"id": &*it.id, "name": &*it.name}));
            let field = field("project", "Space", FieldKind::Choice(all));
            let editor = cx.new(|cx| FieldEditor::new(&field, &now, place.clone(), window, cx));
            self._choosing.clear();
            self.work_type = None;
            self._choosing.push(cx.subscribe_in(
                &editor,
                window,
                |this, editor, event, window, cx| {
                    let chosen = editor.read(cx).value(cx).ok().as_ref().and_then(id_of);
                    if let (FieldEvent::Changed, Some(space)) = (event, chosen)
                        && space != this.draft.space
                    {
                        this.collect(cx);
                        this.draft.space = space;
                        this.leave_place(cx);
                        // It says which type to look for by name in the next space.
                        this.work_type = None;
                        this.reload(window, cx);
                    }
                },
            ));
            self.space = Some(editor);
        }
        let is_right = now_in(&self.work_type, cx).as_deref() == Some(&self.draft.work_type);
        if !is_right && !matches!(self.state, State::Asking) {
            let types = self.types.iter();
            let now = types.clone().find(|it| *it.id == *self.draft.work_type);
            self.work_type = now.map(|now| {
                let now = json!({"id": &*now.id, "name": &*now.name});
                let kind = FieldKind::WorkType(self.types.clone());
                let field = field("issuetype", "Work type", kind);
                cx.new(|cx| FieldEditor::new(&field, &now, place, window, cx))
            });
            if let Some(editor) = &self.work_type {
                self._choosing.truncate(1);
                self._choosing.push(cx.subscribe_in(
                    editor,
                    window,
                    |this, editor, event, window, cx| {
                        let chosen = editor.read(cx).value(cx).ok().as_ref().and_then(id_of);
                        if let (FieldEvent::Changed, Some(id)) = (event, chosen)
                            && id != this.draft.work_type
                        {
                            this.collect(cx);
                            this.draft.work_type = id;
                            this.reload(window, cx);
                        }
                    },
                ));
            }
        }
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // It was about the other form.
        self.draft.reason = None;
        self.problem = None;
        self.load(window, cx);
        self.save_soon(cx);
    }

    /// Whether a parent is one step above this work type, and in the same space for a sub-task.
    fn takes_parent(&self, parent: &Value, cx: &App) -> bool {
        let Some(shell) = self.shell.upgrade() else {
            return true;
        };
        let shell = shell.read(cx);
        let store = shell.copy.store.borrow();
        let kinds = store
            .as_ref()
            .and_then(|it| it.references(RefKind::WorkType).ok());
        let kinds = kinds.unwrap_or_default();
        let level = |id: &str| {
            let kind = kinds.iter().find(|it| it.id == id)?;
            kind.json["hierarchyLevel"].as_i64()
        };
        let own = level(&self.draft.work_type);
        let above = id_of(&parent["fields"]["issuetype"]).and_then(|id| level(&id));
        if own.zip(above).is_some_and(|(own, above)| above != own + 1) {
            return false;
        }
        drop(store);
        let id = id_of(parent).and_then(|id| id.parse().ok());
        let space = id.and_then(|id| shell.item(id));
        let space = space.and_then(|it| id_of(&it.fields["project"]));
        own != Some(-1) || space.is_none_or(|it| it == self.draft.space)
    }

    /// What is on this form of a sentence from Jira, by the name of the field in it.
    fn reasons(&self, form: &Form) -> (Vec<(String, String)>, Option<String>) {
        let (mut fields, mut rest) = (Vec::<(String, String)>::new(), Vec::new());
        // ponytail: goes by the names, because an edit keeps one text. Keep Jira's list of fields
        // with the edit when a site has fields whose names are parts of other sentences.
        let reason = self.draft.reason.as_deref().unwrap_or_default();
        for sentence in reason.split_inclusive(". ").map(str::trim) {
            let text = sentence.to_lowercase();
            let named = form.fields.iter().filter(|it| {
                !is_apart(it) && !it.name.is_empty() && text.contains(&it.name.to_lowercase())
            });
            match named.max_by_key(|it| it.name.len()) {
                Some(field) => match fields.iter_mut().find(|(id, _)| *id == field.id) {
                    Some((_, all)) => *all += &format!(" {sentence}"),
                    None => fields.push((field.id.clone(), sentence.into())),
                },
                None if sentence.is_empty() => {}
                None => rest.push(sentence),
            }
        }
        (fields, (!rest.is_empty()).then(|| rest.join(" ")))
    }

    fn show_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(form), Some(place)) = (self.form.clone(), self.place(cx)) else {
            return;
        };
        let (reasons, rest) = self.reasons(&form);
        if self.draft.reason.is_some() {
            self.problem = rest.map(Into::into);
        }
        let focused = self.focused(window, cx);
        // They stay as they are, with the caret and with what isn't right yet. Another space or
        // work type can have other things to choose.
        let mut old = std::mem::take(&mut self.rows);
        let now = (self.draft.space.clone(), self.draft.work_type.clone());
        if self.rows_of != now {
            if old.iter().any(|row| row.editor.read(cx).is_making()) {
                self.problem = Some("The new goal wasn't ready yet. Choose it again".into());
            }
            old.clear();
            self.rows_of = now;
        }
        self._typing.clear();
        self.blocked.clear();
        self.misfits.clear();
        let mut taken = HashSet::new();
        let mut fields: Vec<&FormField> = form.fields.iter().filter(|it| !is_apart(it)).collect();
        fields.sort_by_key(|it| match &*it.id {
            "summary" => 0,
            "description" => 1,
            _ if it.required => 2,
            _ => 3,
        });
        for field in fields {
            if !can_edit(&field.kind, place.is_subtask) {
                if field.required && field.default.is_none() {
                    self.blocked.push(field.name.clone());
                }
                continue;
            }
            let was = self.draft.fields.get(&field.id).cloned();
            let fitting = was.clone().filter(|value| {
                fits(&field.kind, value)
                    && (field.kind != FieldKind::Parent
                        || is_empty(value)
                        || self.takes_parent(value, cx))
            });
            let has_value = fitting.as_ref().is_some_and(|it| !is_empty(it));
            if has_value {
                taken.insert(field.id.clone());
            }
            let is_named = reasons.iter().any(|(id, _)| *id == field.id);
            let same = old.iter().position(|row| row.field == *field);
            let same = same.map(|at| old.swap_remove(at));
            let is_unread =
                (same.as_ref()).is_some_and(|row| row.editor.read(cx).value(cx).is_err());
            // Each row of the page has its own.
            if field.id == "summary" && self.is_each() {
                continue;
            }
            if !(self.is_fixed(field) || has_value || is_unread || is_named || self.all_fields)
                && !self.chosen.contains(&field.id)
            {
                continue;
            }
            let row = same.unwrap_or_else(|| {
                let value = fitting.or(field.default.clone()).unwrap_or_default();
                let place = place.clone();
                Row {
                    field: field.clone(),
                    editor: cx.new(|cx| FieldEditor::new(field, &value, place, window, cx)),
                    was,
                }
            });
            let editor = row.editor.clone();
            if let Some((_, reason)) = reasons.iter().find(|(id, _)| *id == field.id) {
                let reason = SharedString::from(reason.clone());
                editor.update(cx, |editor, cx| editor.refuse(reason, cx));
            }
            let typing = cx.subscribe_in(&editor, window, |this, _, event, window, cx| {
                match event {
                    FieldEvent::Changed => {
                        this.made = None;
                        this.save_soon(cx);
                        cx.notify();
                    }
                    // Ctrl+Enter and Escape in a long text, which keeps them to itself.
                    FieldEvent::Save(_) => this.send(window, cx),
                    FieldEvent::Cancel => {
                        this.put_away(false, window, cx);
                        window.close_dialog(cx);
                    }
                }
            });
            self._typing.push(typing);
            self.rows.push(row);
        }
        let sprint = self.shell.upgrade().and_then(|shell| {
            let area = shell.read(cx).board_area.read(cx);
            Some(area.names()?.sprint_field()?.to_string())
        });
        // It follows as an edit when it isn't on the form.
        taken.extend(sprint.filter(|_| !place.is_subtask));
        let left = self.draft.fields.iter();
        let left = left.filter(|(id, value)| !taken.contains(*id) && !is_empty(value));
        let left: Vec<String> = left.map(|(id, _)| id.clone()).collect();
        self.misfits = left.iter().map(|id| self.name_of(id, cx)).collect();
        if std::mem::take(&mut self.wants_summary) {
            let wrong = self.rows.iter().find(|row| {
                let mut reasons = reasons.iter();
                reasons.any(|(id, _)| *id == row.field.id)
            });
            let first = wrong.or(self.rows.first()).map(|row| row.editor.clone());
            if let Some(first) = first {
                first.focus_handle(cx).focus(window, cx);
            }
        } else if let Some(field) = focused {
            self.focus_field(&field, window, cx);
        }
        cx.notify();
    }

    /// The field that the keyboard is in.
    fn focused(&self, window: &Window, cx: &App) -> Option<String> {
        let mut rows = self.rows.iter();
        let row = rows.find(|row| row.editor.focus_handle(cx).contains_focused(window, cx))?;
        Some(row.field.id.clone())
    }

    fn focus_field(&self, field: &str, window: &mut Window, cx: &mut App) {
        if let Some(row) = self.rows.iter().find(|row| row.field.id == field) {
            row.editor.focus_handle(cx).focus(window, cx);
        }
    }

    fn name_of(&self, field: &str, cx: &App) -> String {
        let name = self.shell.upgrade().and_then(|shell| {
            let store = shell.read(cx).copy.store.borrow();
            let all = store.as_ref()?.references(RefKind::Field).ok()?;
            Some(all.into_iter().find(|it| it.id == field)?.name)
        });
        name.unwrap_or_else(|| field.into())
    }

    /// Whether a field is always there.
    fn is_fixed(&self, field: &FormField) -> bool {
        field.required || matches!(&*field.id, "summary" | "description")
    }

    /// Shows or hides an optional field from now on, for this space and work type.
    fn choose(&mut self, field: &str, is_on: bool, window: &mut Window, cx: &mut Context<Self>) {
        match is_on {
            true => drop(self.chosen.insert(field.into())),
            false => drop(self.chosen.remove(field)),
        }
        let name = chosen_fields(&self.draft.space, &self.draft.work_type);
        let mut all: Vec<&String> = self.chosen.iter().collect();
        all.sort();
        let json = json!(all).to_string();
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.set(&name, &json, cx));
        self.collect(cx);
        self.show_rows(window, cx);
    }

    fn show_all(&mut self, is_on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.all_fields = is_on;
        let is_on = is_on.to_string();
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.set(ALL_FIELDS, &is_on, cx));
        self.collect(cx);
        self.show_rows(window, cx);
    }

    fn can_send(&self) -> bool {
        matches!(self.state, State::Ready) && self.blocked.is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        if self.made_from().is_empty() {
            self.problem = Some("Tick at least one row".into());
            return cx.notify();
        }
        let mut wrong = None;
        for row in &self.rows {
            if !row.editor.update(cx, |editor, cx| editor.check(cx)) {
                wrong = wrong.or(Some(row.editor.clone()));
            }
        }
        if let Some(wrong) = wrong {
            // Only a field for text comes into view by itself.
            self.reveal.set(Some(wrong.entity_id()));
            cx.notify();
            return wrong.focus_handle(cx).focus(window, cx);
        }
        let mut fields = Map::new();
        for row in &self.rows {
            let value = row.editor.read(cx).value(cx).unwrap_or_default();
            // Otherwise Jira would fill it in again.
            let is_cleared = row.field.default.is_some()
                && (row.was.is_some() || row.editor.read(cx).is_changed(cx));
            if !is_empty(&value) || is_cleared {
                fields.insert(row.field.id.clone(), value);
            }
        }
        // The same for one that isn't shown any more.
        let form = self.form.iter().flat_map(|it| &it.fields);
        for field in form.filter(|it| it.default.is_some()) {
            let is_shown = self.rows.iter().any(|row| row.field.id == field.id);
            let value = self.draft.fields.get(&field.id);
            if let Some(value) = value.filter(|it| !is_shown && is_empty(it)) {
                fields.insert(field.id.clone(), value.clone());
            }
        }
        self.collect(cx);
        match self.save_new(fields, cx) {
            Ok(ids) => self.is_sent(&ids, window, cx),
            Err(reason) => {
                self.problem = Some(reason.into());
                cx.notify();
            }
        }
    }

    fn is_each(&self) -> bool {
        self.draft.page.as_ref().is_some_and(|it| it.is_each)
    }

    /// A summary for each work item that it makes, or `None` for the one in the field.
    fn made_from(&self) -> Vec<Option<(FromPage, String)>> {
        match self.draft.page.as_ref().filter(|it| it.is_each) {
            Some(page) => page.ticked().map(Some).collect(),
            None => vec![None],
        }
    }

    /// Gives the ids, from top to bottom.
    fn save_new(
        &self,
        fields: Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Result<Vec<u64>, String> {
        const CLOSING: &str = "Jirst is closing";
        let (Some(shell), Some(form)) = (self.shell.upgrade(), &self.form) else {
            return Err(CLOSING.into());
        };
        let known = |id: &str| form.statuses.iter().any(|it| it.id == id);
        let wanted = self.draft.status.clone().filter(|it| known(&it.id));
        let chosen = wanted.is_some();
        let first = || first_status(&form.statuses).cloned();
        let status = wanted
            .or_else(first)
            .ok_or("Jirst doesn't know which status it gets")?;
        let work_type = self.types.iter().find(|it| *it.id == self.draft.work_type);
        let work_type = work_type.ok_or("Choose a work type")?;
        let files = &self.draft.files;
        if !files.is_empty() && !self.may_attach(cx) {
            return Err("You can't add attachments in this space. Remove them first".into());
        }
        let is_gone =
            |id: &&String| !new_files::is_waiting(id) && new_files::file(id, cx).is_none();
        if files.iter().any(|id| is_gone(&id)) {
            return Err("An attachment isn't there any more. Remove it first".into());
        }
        let parts = self.made_from();
        if parts.len() > 1 && !files.is_empty() {
            return Err(
                "Attachments go along with one work item, not with several. Remove them first"
                    .into(),
            );
        }
        let draft = self.draft.clone();
        let is_subtask = self.place_is_subtask(cx).unwrap_or_default();
        shell.update(cx, |shell, cx| {
            let space = shell.spaces().iter().find(|it| it.id == draft.space);
            let space = space.ok_or("This space is gone")?;
            let new = NewItem {
                space: json!({"id": space.id, "key": space.json["key"], "name": space.name}),
                work_type: shell.work_type_json(work_type, cx),
                fields,
                status,
                chosen,
            };
            if let Some(id) = draft.item {
                return shell
                    .change_new(id, new, &draft.files, cx)
                    .map(|()| vec![id]);
            }
            let mut then = draft.then;
            // The one it goes next to can be discarded meanwhile, such as the one before it with
            // "Create another". Then it goes where Jira puts it.
            then.retain(|step| match step.change {
                Change::Rank {
                    place: Place::Before(next) | Place::After(next),
                    ..
                } => next == 0 || shell.item(next).is_some(),
                _ => true,
            });
            let files = draft.files.iter().filter_map(|it| new_files::file(it, cx));
            then.extend(files.map(|file| Step {
                item: 0,
                change: add_change(&file),
                after: Vec::new(),
            }));
            if !is_subtask {
                then.extend(shell.sprint_after(&draft.fields, form, cx));
            }
            let mut links = Vec::new();
            let all = parts.into_iter().map(|part| {
                let (id, mut new) = (new_id(), new.clone());
                let whole = draft.page.as_ref().map(|it| it.from.clone());
                let from = match part {
                    Some((from, summary)) => {
                        new.fields.insert("summary".into(), json!(summary));
                        Some(from)
                    }
                    None => whole,
                };
                links.extend(from.map(|from| (id, from)));
                (id, new)
            });
            let all: Vec<_> = all.collect();
            let ids: Vec<u64> = all.iter().map(|it| it.0).collect();
            if let Some(page) = &draft.page {
                then.extend(shell.link_to_page(page, &draft.space));
            }
            shell.expect_links(&links)?;
            if let Err(why) = shell.add_all_new(draft.plan, all, &then, cx) {
                shell.forget_links(&ids);
                return Err(why);
            }
            shell.used_type(&draft.space, work_type, cx);
            Ok(ids)
        })
    }

    /// Another space can be one that the open board doesn't have. There it has no sprint of this
    /// board and no place among its work items.
    fn leave_place(&mut self, cx: &App) {
        if self.draft.column.is_none() && self.draft.backlog.is_none() {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let area = shell.read(cx).board_area.read(cx);
        let board = self.draft.backlog.as_deref();
        if board.is_none_or(|it| area.has_open(it)) && area.can_create_in(&self.draft.space) {
            return;
        }
        let is_place =
            |step: &Step| matches!(step.change, Change::Rank { .. } | Change::OnBoard { .. });
        self.draft.then.retain(|step| !is_place(step));
        (self.draft.column, self.draft.backlog) = (None, None);
        // One that someone chose stays, and the form says it when that doesn't fit.
        let sprint = area.names().and_then(|it| it.sprint_field());
        if let Some(field) = sprint
            && self.draft.fields.get(field) == self.start.get(field)
        {
            self.draft.fields.remove(field);
            self.start.remove(field);
            // It would put the sprint back.
            self.rows.retain(|row| row.field.id != field);
        }
    }

    /// With "Create another", each one comes below the one before it.
    fn next_goes_below(&mut self, id: u64, area: &BoardArea) {
        let mut steps = self.draft.then.iter_mut();
        let rank = steps.find(|it| it.item == 0 && matches!(it.change, Change::Rank { .. }));
        if let Some(step) = rank
            && let Some((_, change)) = area.rank_changes(&[0], Place::After(id)).pop()
        {
            step.change = change;
        }
    }

    /// It is saved, so the dialog closes or makes room for the next one.
    fn is_sent(&mut self, ids: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        // There is always one, and only a page gives more.
        let Some(id) = ids.first().copied() else {
            return;
        };
        let part = self.made_from().into_iter().next().flatten();
        let summary = part.map_or_else(|| self.summary(cx), |it| it.1);
        let from_page = self.draft.page.take().map(|_| match ids.len() {
            1 => "Its link comes on the page once Jira has it",
            _ => "Their links come on the page once Jira has them",
        });
        if self.draft.another && self.draft.item.is_none() {
            let created = match ids.len() {
                1 => format!("Created '{}'", shortened(&summary)),
                count => format!("Created {count} work items"),
            };
            let shell = self.shell.upgrade();
            let more = shell.as_ref().and_then(|shell| {
                let (column, backlog) = (&self.draft.column, &self.draft.backlog);
                shell
                    .read(cx)
                    .not_in_place(id, column.as_deref(), backlog.as_deref(), cx)
            });
            let more = more.or(from_page.map(String::from));
            if let Some(shell) = shell {
                self.next_goes_below(id, shell.read(cx).board_area.read(cx));
            }
            self.made = Some(match more {
                Some(more) => format!("{created}. {more}").into(),
                None => created.into(),
            });
            for field in ["summary", "description"] {
                self.draft.fields.remove(field);
            }
            // The next one starts with what is left.
            self.rows.clear();
            self.start = self.draft.fields.clone();
            self.draft.files.clear();
            self.start_files.clear();
            self.start_page = None;
            self.problem = None;
            self.wants_summary = true;
            self.show_rows(window, cx);
            let _ = self.shell.update(cx, |shell, cx| shell.set(DRAFT, "", cx));
            return;
        }
        self.is_open = false;
        self._saving = Task::ready(());
        let is_change = self.draft.item.is_some();
        let (column, backlog) = (self.draft.column.take(), self.draft.backlog.take());
        let plan = self.draft.plan.take();
        let count = ids.len();
        let _ = self.shell.update(cx, |shell, cx| {
            shell.forget_create(cx);
            if !is_change {
                let more = shell.not_in_place(id, column.as_deref(), backlog.as_deref(), cx);
                let more = more.or(from_page.map(String::from));
                match plan {
                    _ if count > 1 => {
                        let more = more.unwrap_or_default();
                        shell.inform(format!("Created {count} work items. {more}"), cx);
                    }
                    // Its row says so. It has no page to open.
                    Some(_) => shell.inform("Created in the plan".into(), cx),
                    None => shell.say_created(id, more, cx),
                }
            }
        });
        window.close_dialog(cx);
    }

    /// Jira gave a new work item its real id. This can name it, such as with its parent.
    pub(crate) fn is_real(
        &mut self,
        (was, id, key): (u64, u64, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.collect(cx);
        let old = was.to_string();
        let real = |json: &str| {
            json.replace(&new_key(was), key)
                .replace(&old, &id.to_string())
        };
        let json = self.json();
        if !json.contains(&old) {
            return;
        }
        let start = serde_json::to_string(&self.start).unwrap_or_default();
        let (draft, start) = (
            serde_json::from_str(&real(&json)),
            serde_json::from_str(&real(&start)),
        );
        let (Ok(draft), Ok(start)) = (draft, start) else {
            return;
        };
        let focused = self.focused(window, cx);
        // These still have the old id. In the others, someone can be typing.
        let fields = &self.draft.fields;
        self.rows.retain(|row| {
            let value = fields.get(&row.field.id);
            !value.is_some_and(|it| it.to_string().contains(&old))
        });
        (self.draft, self.start) = (draft, start);
        // Without a form, that is still on its way.
        if self.is_open && matches!(self.state, State::Ready) {
            self.show_rows(window, cx);
            if let Some(field) = focused {
                self.focus_field(&field, window, cx);
            }
        }
    }
}

impl Shell {
    /// The files that go after a new work item, by the id and name of their attachment. Without
    /// the pictures in its texts.
    fn files_of_new(&self, item: u64) -> Vec<(String, String)> {
        let store = self.copy.store.borrow();
        let edits = store.as_ref().and_then(|it| it.edits().ok());
        let edits = edits.into_iter().flatten().filter(|it| it.item == item);
        let files = edits.filter_map(|edit| match edit.change {
            Change::AddFile {
                name, mark: None, ..
            } => Some((format!("edit-{}", edit.id), name)),
            _ => None,
        });
        files.collect()
    }

    /// Sends a refused new work item again, with other answers and these files.
    fn change_new(
        &mut self,
        id: u64,
        new: NewItem,
        files: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let edit = self.create_of(id).map(|it| it.id);
        let gone = self.files_of_new(id).into_iter();
        let gone = gone.filter(|(file, _)| !files.contains(file));
        let gone = gone.map(|(id, name)| Change::RemoveFile { id, name });
        let added = files.iter().filter(|it| !new_files::is_waiting(it));
        let added = added.filter_map(|it| new_files::file(it, cx));
        let changes: Vec<_> = gone.chain(added.map(|it| add_change(&it))).collect();
        let now = Utc::now();
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => {
                let change = || {
                    store.change_new(id, new)?;
                    for change in changes {
                        store.add_edit(id, change, now)?;
                    }
                    store.retry_edit(edit.ok_or(EditError::Gone)?, None)
                };
                change()
            }
            None => return Err("Jirst is closing".into()),
        };
        done.map_err(|error| match error {
            EditError::Gone if !is_new(self.id_now(id)) || edit.is_none() => {
                "Jira has this work item by now, or it was discarded. Discard this, and change \
                 the work item itself"
                    .into()
            }
            error => error.to_string(),
        })?;
        self.edited(id, None, cx);
        Ok(())
    }
}

impl CreateForm {
    /// The choice between the selected words and every row around them, with those rows.
    fn page_rows(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let page = self.draft.page.as_ref().filter(|it| it.rows.len() > 1)?;
        let each = Checkbox::new("for-each-row")
            .label(page.each_label())
            .checked(page.is_each)
            .on_click(cx.listener(|this, is_on: &bool, window, cx| {
                this.collect(cx);
                if let Some(page) = &mut this.draft.page {
                    page.is_each = *is_on;
                }
                this.problem = None;
                this.show_rows(window, cx);
                this.save_soon(cx);
            }));
        let rows = page.rows.iter().enumerate().filter(|_| page.is_each);
        let rows = rows.map(|(at, (line, is_on))| {
            let label = match line.has_item {
                true => format!("{} (has a work item already)", line.summary),
                false => line.summary.clone(),
            };
            let tick = Checkbox::new(("page-row", at)).label(label).checked(*is_on);
            tick.on_click(cx.listener(move |this, is_on: &bool, _, cx| {
                let rows = this.draft.page.as_mut().map(|it| &mut it.rows);
                if let Some(row) = rows.and_then(|it| it.get_mut(at)) {
                    row.1 = *is_on;
                }
                this.problem = None;
                this.save_soon(cx);
                cx.notify();
            }))
        });
        let rows: Vec<_> = rows.collect();
        let list = (!rows.is_empty()).then(|| {
            let list = v_flex().id("page-rows").role(Role::List).test_support();
            list.pl_6().gap_2().children(rows)
        });
        let all = v_flex().pb_4().gap_2().child(each).children(list);
        Some(all.into_any_element())
    }
}

impl Focusable for CreateForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(crate) fn quoted(names: &[String]) -> String {
    let names: Vec<_> = names.iter().map(|name| format!("'{name}'")).collect();
    match names.as_slice() {
        [all @ .., last] if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        names => names.concat(),
    }
}

impl CreateForm {
    /// Which optional fields this form has.
    fn configure(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown: HashSet<&str> = self.rows.iter().map(|row| &*row.field.id).collect();
        let place_is_subtask = self.place_is_subtask(cx).unwrap_or_default();
        let fields = self.form.iter().flat_map(|it| &it.fields);
        let fields = fields.filter(|it| !is_apart(it) && can_edit(&it.kind, place_is_subtask));
        let boxes = fields.map(|field| {
            let id = field.id.clone();
            let has_value = self.rows.iter().any(|row| {
                let value = || row.editor.read(cx).value(cx).unwrap_or_default();
                row.field.id == id && !is_empty(&value())
            });
            let is_fixed = self.is_fixed(field) || has_value || self.all_fields;
            Checkbox::new(SharedString::from(format!("show-{id}")))
                .label(field.name.clone())
                .checked(shown.contains(&*id))
                .disabled(is_fixed)
                .on_click(cx.listener(move |this, is_on: &bool, window, cx| {
                    this.choose(&id, *is_on, window, cx);
                }))
        });
        let boxes: Vec<_> = boxes.collect();
        let all = Checkbox::new("show-all")
            .label("All fields")
            .checked(self.all_fields)
            .on_click(cx.listener(|this, is_on: &bool, window, cx| {
                this.show_all(*is_on, window, cx);
            }));
        let content = Rc::new(RefCell::new(Some((all, boxes))));
        let button = Button::new("configure")
            .ghost()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label("Configure fields")
            .disabled(!matches!(self.state, State::Ready));
        Popover::new("configure-fields")
            .open(self.is_configuring)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                this.is_configuring = *open;
                cx.notify();
            }))
            .trigger(button)
            .content(move |_, _, cx| {
                let content = content.borrow_mut().take();
                let content = content.map(|(all, boxes)| {
                    v_flex()
                        .w(px(260.))
                        .gap_3()
                        .child(all)
                        .child(div().h_px().bg(cx.roles().line))
                        .child(
                            v_flex()
                                .id("choose-fields")
                                .max_h(px(300.))
                                .gap_2()
                                .children(boxes)
                                .overflow_y_scrollbar(),
                        )
                });
                div().children(content)
            })
    }

    fn place_is_subtask(&self, cx: &App) -> Option<bool> {
        let shell = self.shell.upgrade()?;
        let area = shell.read(cx).board_area.read(cx);
        Some(area.names()?.work_type(&self.draft.work_type)?.is_subtask)
    }

    /// Whether files can go along, as far as anyone knows.
    fn may_attach(&self, cx: &App) -> bool {
        let Some(shell) = self.shell.upgrade() else {
            return false;
        };
        // A plan has no place for them.
        self.draft.plan.is_none() && new_files::may_attach(&self.draft.space, &shell.read(cx).copy)
    }

    fn take_files(&mut self, files: &RichTextEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            let problem = "The form isn't here yet. Add your files once it is";
            return new_files::say(vec![problem.into()], window, cx);
        }
        if !self.may_attach(cx) {
            return new_files::say(vec![new_files::NOT_ALLOWED.into()], window, cx);
        }
        let (files, mut problems) = new_files::read_all(files, cx);
        let added = new_files::add(files, &mut problems, cx);
        if !added.is_empty() {
            // They are the last field, and would come in out of sight.
            self.scroll.scroll_to_bottom();
        }
        self.draft.files.extend(added.into_iter().map(|it| it.id));
        new_files::say(problems, window, cx);
        self.save_soon(cx);
        cx.notify();
    }

    /// The files that go along.
    fn files(&self, cx: &mut Context<Self>) -> form::Field {
        let rows = self.draft.files.iter().map(|id| {
            let known = new_files::about(id, cx);
            let (name, bytes) = known.unwrap_or(("Missing file".into(), 0));
            let look = new_files::picture(id, cx);
            let remove = {
                let id = id.clone();
                Button::new(SharedString::from(format!("remove-{id}")))
                    .ghost()
                    .small()
                    .icon(Icon::new(IconName::X).text_color(cx.roles().text_muted))
                    .tooltip("Remove")
                    .accessibility_label(format!("Remove {name}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.draft.files.retain(|it| *it != id);
                        this.save_soon(cx);
                        cx.notify();
                    }))
            };
            let words = h_flex()
                .id(SharedString::from(format!("new-{id}")))
                .role(Role::ListItem)
                .aria_label(format!("{name}, {}", size_text(bytes)))
                .test_support()
                .flex_1()
                .min_w_0()
                .gap_2p5()
                .child(
                    preview(&look, new_files::is_picture(&name), cx)
                        .w_12()
                        .h_9(),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .text_sm()
                        .child(cut_off("name", name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.roles().text_muted)
                                .child(size_text(bytes)),
                        ),
                );
            h_flex().gap_1().child(words).child(remove)
        });
        let rows: Vec<_> = rows.collect();
        let choose = Button::new("attach-new")
            .small()
            .outline()
            .icon(IconName::Paperclip)
            .label("Add attachment")
            .on_click(cx.listener(|_, _, window, cx| {
                let choosing = new_files::choose(cx);
                cx.spawn_in(window, async move |this, cx| {
                    let files = RichTextEvent::Files(choosing.await);
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.take_files(&files, window, cx);
                    });
                })
                .detach();
            }));
        let content = v_flex().gap_2().items_start();
        let list = v_flex().w_full().gap_1().children(rows);
        let content = content
            .when(!self.draft.files.is_empty(), |it| it.child(list))
            .child(choose);
        form::field().label("Attachments").child(content)
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        match &self.state {
            State::Asking => div()
                .min_h(self.height.get())
                .child(note("Asking Jira…", cx))
                .into_any_element(),
            State::Failed(text, can_try) => v_flex()
                .gap_3()
                .items_start()
                .child(
                    problem(text.clone(), cx)
                        .id("failed")
                        .role(Role::Alert)
                        .aria_label(text.clone())
                        .test_support(),
                )
                .when(*can_try, |it| {
                    let again = Button::new("ask-again").label("Try again");
                    it.child(again.on_click(cx.listener(|this, _, window, cx| {
                        this.wants_summary = true;
                        this.load(window, cx);
                    })))
                })
                .into_any_element(),
            State::Ready if !self.blocked.is_empty() => {
                let text = format!("Jirst can't fill in {} yet", quoted(&self.blocked));
                let site = self.shell.upgrade().map(|shell| {
                    let site = &shell.read(cx).session().credentials.site;
                    in_browser(site, &self.draft.space, &self.draft.work_type)
                });
                let link = site.map(|url| {
                    let link = web_link("create-in-browser", "Create in browser", url);
                    h_flex().px_3().child(link)
                });
                let body = v_flex().child(note(text, cx)).children(link);
                body.into_any_element()
            }
            State::Ready => {
                let rows = self.rows.iter().map(|row| {
                    let (reveal, id) = (self.reveal.clone(), row.editor.entity_id());
                    let scroll = self.scroll.clone();
                    let editor = div().child(row.editor.clone());
                    let editor = editor.on_prepaint(move |bounds, window, _| {
                        if reveal.get() != Some(id) {
                            return;
                        }
                        reveal.set(None);
                        let view = scroll.bounds();
                        // With its name above it.
                        let under = view.top() - (bounds.top() - px(28.));
                        let over = bounds.bottom() - view.bottom();
                        if under > px(0.) || over > px(0.) {
                            let mut offset = scroll.offset();
                            offset.y += if under > px(0.) { under } else { -over };
                            scroll.set_offset(offset);
                            window.refresh();
                        }
                    });
                    form::field()
                        .label(row.field.name.clone())
                        .required(row.field.required)
                        .child(editor)
                });
                // Also those from before someone chose a space where they can't go.
                let has_files = self.may_attach(cx) || !self.draft.files.is_empty();
                let files = has_files.then(|| self.files(cx));
                let fields = v_flex()
                    .id("fields")
                    // What is around it takes about 350.
                    .max_h((window.viewport_size().height - px(350.)).max(px(200.)))
                    // Room for the focus rings, which would be cut off.
                    .p_1()
                    // The scrollbar is beside the fields.
                    .pr_4()
                    .children(self.page_rows(cx))
                    .child(form::v_form().children(rows).children(files))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll);
                let height = self.height.clone();
                let fields = div().m_neg_1().mr_neg_4().child(fields);
                let fields = fields.vertical_scrollbar(&self.scroll);
                // Without the room around it.
                let fields =
                    fields.on_prepaint(move |bounds, _, _| height.set(bounds.size.height - px(8.)));
                fields.into_any_element()
            }
        }
    }
}

impl Render for CreateForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_ready = matches!(self.state, State::Ready);
        let half = |label: &'static str, editor: &Option<Entity<FieldEditor>>| {
            let name = div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label);
            let editor = editor.clone();
            // It comes back in a moment.
            let is_there = editor.is_some() || matches!(self.state, State::Asking);
            let name = is_there.then_some(name);
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .children(name)
                .children(editor)
        };
        let selectors = h_flex()
            .items_start()
            .gap_4()
            .child(half("Space", &self.space))
            .child(half("Work type", &self.work_type));
        let misfits = (is_ready && !self.misfits.is_empty()).then(|| {
            let back = match self.misfits.len() {
                1 => "It comes back",
                _ => "They come back",
            };
            let names = self.misfits.join(", ");
            let text = format!("Not on this form: {names}. {back} when you switch back.");
            div()
                .id("misfits")
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .text_color(cx.roles().text_muted)
                .child(text)
        });
        let made = self.made.clone().map(|text| {
            h_flex()
                .id("made")
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .gap_2()
                .text_sm()
                .child(
                    Icon::new(IconName::CircleCheck)
                        .small()
                        .text_color(cx.roles().success),
                )
                .child(div().min_w_0().child(text))
        });
        let another = Checkbox::new("another")
            .label("Create another")
            .checked(self.draft.another)
            .on_click(cx.listener(|this, is_on: &bool, _, cx| {
                this.draft.another = *is_on;
                cx.notify();
            }));
        let discard = Button::new("discard-new")
            .ghost()
            .label("Discard")
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.is_filled_in(cx) {
                    this.put_away(false, window, cx);
                    return window.close_dialog(cx);
                }
                let shell = this.shell.clone();
                // It reads this form, which is busy now.
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.ask_forget(window, cx));
                });
            }));
        let minimize = Button::new("minimize")
            .label("Minimize")
            .on_click(cx.listener(|this, _, window, cx| {
                this.put_away(true, window, cx);
                window.close_dialog(cx);
            }));
        let send = Button::new("create-item")
            .primary()
            .label(match self.made_from().len() {
                count if self.is_each() && count > 0 => format!("Create {count}"),
                _ => "Create".into(),
            })
            .disabled(!self.can_send())
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        if !cx.has_active_drag() {
            self.files_over = None;
        }
        let lands = is_ready && self.may_attach(cx) && !new_files::is_over_text(cx);
        let is_over = self.files_over.filter(|_| lands);
        let drop_hint = is_over.map(|_| new_files::drop_hint("drop-in-form", "Drop to attach", cx));
        let edge = is_over.filter(|it| *it).map(|_| {
            let edge = div().absolute().inset(px(-8.)).rounded(cx.theme().radius);
            edge.border_2().border_color(cx.roles().accent_text)
        });
        v_flex()
            .id("create-form")
            .key_context("CreateForm")
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .on_action(cx.listener(|this, _: &Send, window, cx| this.send(window, cx)))
            .on_action(cx.listener(
                |this, _: &PasteFiles, window, cx| match clipboard::files(cx) {
                    Some(files) => this.take_files(&files, window, cx),
                    None => cx.propagate(),
                },
            ))
            .on_drag_move(
                cx.listener(|this, drag: &DragMoveEvent<ExternalPaths>, window, cx| {
                    let is_over = Some(new_files::follow(drag, window, cx));
                    if this.files_over != is_over {
                        this.files_over = is_over;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                let files = RichTextEvent::Files(files.paths().to_vec());
                this.take_files(&files, window, cx);
            }))
            .gap_4()
            .child(selectors)
            .children(self.draft.plan.is_some().then(|| {
                let text = "It goes into the plan. Jira gets it when you save it there.";
                div().mx_neg_3().child(note(text, cx))
            }))
            .children(self.draft.page.as_ref().map(|page| {
                let title = &page.title;
                let text = format!("Made from “{title}”. That page gets a link behind the words.");
                div().mx_neg_3().child(note(text, cx))
            }))
            .children(misfits)
            // Above the buttons.
            .child(
                div()
                    .relative()
                    .child(self.body(window, cx))
                    .children(drop_hint),
            )
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx).id("problem").role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .children(made)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .when(self.draft.item.is_none(), |line| line.child(another))
                    .when(!matches!(self.state, State::Failed(..)), |line| {
                        line.child(self.configure(cx))
                    })
                    .child(div().flex_1())
                    .child(discard)
                    .child(minimize)
                    .child(send),
            )
            .children(edge)
    }
}
