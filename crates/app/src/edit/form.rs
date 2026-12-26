//! The form of a move that asks for more information.

use std::rc::Rc;

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, Task, WeakEntity, Window,
    base::{TestSupportExt, actions::Cancel},
    component::{
        WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        form, h_flex,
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
    edits::{Change, Edit, EditState, Place, Transition},
    facts::Named,
    jql::Names,
    model::WorkItem,
    service,
};
use serde_json::{Value, json};

use super::{
    ask,
    comment::{About, CommentEditor, CommentEvent, Purpose},
    many::work_items,
    older_change, status, why,
};
use crate::{
    board::{
        BoardArea,
        card::{browse_url, shown_key},
    },
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, can_edit, value_of},
    shell::Shell,
    theme::ActiveRoles,
    ui::{clamped, problem, web_link},
};

struct Row {
    field: FormField,
    editor: Entity<FieldEditor>,
    /// Filled in before, for a move that Jira refused.
    was_typed: bool,
    /// The work items have different values.
    is_mixed: bool,
}

enum State {
    Asking,
    /// Why there is no form.
    Failed(SharedString),
    Ready,
}

/// Below a field that starts empty because of that.
const MIXED: &str = "These work items have different values now. What you fill in replaces them.";

/// What someone filled in before, for a move that Jira refused.
#[derive(Clone, Default)]
struct Typed {
    form: Option<Value>,
    comment: Option<Change>,
}

/// A form that several work items need for the same move.
pub(super) struct Asked {
    pub items: Vec<u64>,
    pub transition: Transition,
    /// Where they go after it.
    pub then: Option<Place>,
}

pub struct MoveForm {
    shell: WeakEntity<Shell>,
    /// It asks Jira about the first one. The others have the same transition.
    items: Vec<u64>,
    key: String,
    summary: String,
    transition: Transition,
    then: Option<Place>,
    /// The edit that gets these answers. Without it, the form makes a new one.
    edit: Option<Edit>,
    typed: Typed,
    state: State,
    rows: Vec<Row>,
    /// Required fields that Jirst can't fill in.
    blocked: Vec<String>,
    /// The others that it can't fill in.
    left_out: Vec<String>,
    /// Not when Jirst doesn't know who would read it.
    comment: Option<Entity<CommentEditor>>,
    /// It moves the work item to another status.
    is_move: bool,
    /// Of the whole form.
    problem: Option<SharedString>,
    cancel: FocusHandle,
    _asking: Task<()>,
    _typing: Vec<Subscription>,
}

/// Lines up with the rest of the form.
fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .mx_neg_3()
        .child(super::note(text, cx))
        .into_any_element()
}

fn is_in(all: &[Named], value: &Value) -> bool {
    all.iter().any(|it| value["id"] == *it.id)
}

/// Earlier answers, without what can't be chosen any more.
fn still_there(kind: &FieldKind, answer: &Value) -> Option<Value> {
    match kind {
        FieldKind::Choice(all) if !answer.is_null() => is_in(all, answer).then(|| answer.clone()),
        FieldKind::Choices(all) | FieldKind::Versions(all) | FieldKind::Components(all) => {
            let left = answer.as_array().into_iter().flatten();
            let left = left.filter(|it| is_in(all, it));
            Some(left.cloned().collect())
        }
        _ => Some(answer.clone()),
    }
}

impl Shell {
    /// Opens the form of a move. Nothing changes until it is sent.
    pub(super) fn ask_form(
        &mut self,
        item: u64,
        transition: Transition,
        then: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saving takes the place of a refused move, with what was filled in for that.
        let Some(new) = self.move_change(item, &transition, None) else {
            return;
        };
        let is_refused = |edit: &&Edit| {
            let is_move = matches!(edit.change, Change::Status { .. } | Change::Action { .. });
            let is_refused = matches!(edit.state, EditState::Refused { .. });
            edit.item == item && is_move && is_refused && new.replaces(&edit.change)
        };
        let edits = &self.editing.edits;
        let typed = edits.iter().rev().find(is_refused).map(|edit| Typed {
            form: form_of(&edit.change),
            comment: self.comment_with(edit.id),
        });
        self.open_form(
            vec![item],
            transition,
            then,
            None,
            typed.unwrap_or_default(),
            window,
            cx,
        );
    }

    /// Opens the form of an edit that Jira wants more or other answers for.
    pub(super) fn fill_in(&mut self, edit: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.item_in_jira(edit.item);
        let Some(now) = now.as_ref().and_then(status::status_of) else {
            return;
        };
        let (id, name, to, looped) = match &edit.change {
            Change::Status { transition, to, .. } => (transition, &to.name, to.clone(), false),
            Change::Action {
                transition, name, ..
            } => (transition, name, now, true),
            _ => return,
        };
        let transition = Transition {
            id: id.clone(),
            name: name.clone(),
            to,
            has_form: true,
            looped,
        };
        let typed = Typed {
            form: form_of(&edit.change),
            comment: self.comment_with(edit.id),
        };
        let item = edit.item;
        self.open_form(
            vec![item],
            transition,
            None,
            Some(edit.clone()),
            typed,
            window,
            cx,
        );
    }

    /// Opens the next form that some of several work items need, when no other one is open.
    pub(super) fn next_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outside_plan(cx, |shell, cx| shell.open_next(window, cx));
    }

    fn open_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.has_form && window.has_active_dialog(cx) {
            return;
        }
        while let Some(asked) = self.editing.forms.pop_front() {
            let Asked {
                items,
                transition,
                then,
            } = asked;
            // Someone can have deleted one while another form was open.
            let (items, gone): (Vec<u64>, Vec<u64>) = items
                .into_iter()
                .partition(|item| self.move_change(*item, &transition, None).is_some());
            self.board_area
                .update(cx, |area, cx| area.put_all_back(&gone, cx));
            match items[..] {
                [] => {}
                [item] => return self.ask_form(item, transition, then, window, cx),
                _ => {
                    let typed = Typed::default();
                    return self.open_form(items, transition, then, None, typed, window, cx);
                }
            }
        }
    }

    /// A form is closed, saved or not. What isn't saved goes back to where it was.
    fn form_closed(&mut self, items: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        self.editing.has_form = false;
        items
            .iter()
            .for_each(|item| drop(self.editing.folded.remove(item)));
        // A new one can have its real id by now.
        let items: Vec<u64> = items.iter().map(|item| self.id_now(*item)).collect();
        self.board_area
            .update(cx, |area, cx| area.put_all_back(&items, cx));
        // After the dialog gave the keyboard back.
        let shell = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.next_form(window, cx));
        });
    }

    /// The comment that goes with a move.
    fn comment_with(&self, id: i64) -> Option<Change> {
        let mut edits = self.editing.edits.iter();
        let found = edits.find(|it| it.change.is_new_comment() && it.after.contains(&id));
        found.map(|edit| edit.change.clone())
    }

    /// For the fields of a form about this work item, with what the local copy knows about them.
    pub(super) fn field_place(&self, item: &WorkItem, cx: &App) -> Option<FieldPlace> {
        let form = FormOf::of(item)?;
        let known = Known {
            copy: &self.copy,
            board_area: &self.board_area,
            me: self.me(),
            questions: self.editing.questions.clone(),
        };
        Some(FieldPlace {
            help: Rc::new(Help::read(known, &form, Rc::default(), cx)),
            is_subtask: form.is_subtask(self.board_area.read(cx)),
            space: form.space,
            space_key: form.space_key,
            item: Some(item.key.clone()),
            in_panel: false,
            estimate_of: None,
        })
    }

    /// Whether a customer reads the comments on this. `None` when Jirst doesn't know.
    pub(crate) fn is_request(&self, item: &WorkItem) -> Option<bool> {
        self.copy.store.borrow().as_ref()?.is_request(item).ok()?
    }

    /// The same comment, for whoever reads it on this work item. It never goes to a customer
    /// unless someone chose that. `None` when Jirst doesn't know who would read it.
    pub(crate) fn comment_for(&self, item: &WorkItem, comment: &Change) -> Option<Change> {
        let is_request = self.is_request(item)?;
        Some(match comment {
            Change::AddComment {
                body,
                to_customer: false,
            } if is_request => Change::AddNote {
                text: service::as_text(body),
            },
            Change::AddNote { text } if !is_request => Change::AddComment {
                body: service::as_document(text),
                to_customer: false,
            },
            comment => comment.clone(),
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "only the functions above call it"
    )]
    fn open_form(
        &mut self,
        items: Vec<u64>,
        transition: Transition,
        then: Option<Place>,
        edit: Option<Edit>,
        typed: Typed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = items
            .iter()
            .find_map(|item| Some((*item, self.item(*item)?)));
        let Some((item, now)) = found else { return };
        // The comment of an edit that waits is an edit of its own already.
        let has_comment = edit.is_some() && typed.comment.is_some();
        // Any of them can be a request, and then someone has to choose who reads the comment.
        let is_request = items.iter().try_fold(false, |any, item| {
            Some(any | self.is_request(&self.item(*item)?)?)
        });
        let takes_comment = !has_comment && is_request.is_some();
        let change = self.move_change(item, &transition, None);
        let is_move = matches!(change, Some(Change::Status { .. }));
        let shell = cx.weak_entity();
        let about = About {
            shell: shell.clone(),
            copy: self.copy.clone(),
            board_area: self.board_area.clone(),
            questions: self.editing.questions.clone(),
            item,
            pictures: Rc::default(),
        };
        self.editing.has_form = true;
        let title: SharedString = transition.name.clone().into();
        let all: Rc<[u64]> = items.clone().into();
        let view = cx.new(|cx| {
            let comment = takes_comment.then(|| {
                let body = typed.comment.clone();
                let purpose = Purpose::Move { body };
                cx.new(|cx| CommentEditor::new(about, is_request, purpose, window, cx))
            });
            let mut form = MoveForm {
                shell,
                items,
                key: now.key,
                summary: now.fields["summary"].as_str().unwrap_or_default().into(),
                transition,
                then,
                edit,
                typed,
                state: State::Asking,
                rows: Vec::new(),
                blocked: Vec::new(),
                left_out: Vec::new(),
                _typing: Vec::new(),
                comment,
                is_move,
                problem: None,
                cancel: cx.focus_handle(),
                _asking: Task::ready(()),
            };
            if let Some(comment) = &form.comment {
                let typing = cx.subscribe_in(
                    comment,
                    window,
                    |form: &mut MoveForm, _, event, window, cx| match event {
                        CommentEvent::Send => form.send(window, cx),
                        CommentEvent::Changed => form.changed(cx),
                        // The dialog asks first when something is filled in.
                        CommentEvent::Left => window.dispatch_action(Box::new(Cancel), cx),
                        CommentEvent::Opened | CommentEvent::Saved => {}
                    },
                );
                form._typing.push(typing);
            }
            form
        });
        view.update(cx, |form, cx| {
            form.ask(self.editing.questions.clone(), window, cx);
        });
        let shell = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (form, closing) = (view.clone(), view.clone());
            let (shell, leaving) = (shell.clone(), shell.clone());
            let (all, left) = (all.clone(), all.clone());
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .w(px(480.))
                // A click next to it would throw away what someone typed.
                .overlay_closable(false)
                .entrance(DialogEntrance::None)
                .on_cancel(move |_, window, cx| {
                    let is_changed = closing.read(cx).is_changed(cx);
                    if is_changed {
                        ask_close(left.clone(), leaving.clone(), window, cx);
                    }
                    !is_changed
                })
                .on_ok(move |_, window, cx| {
                    form.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when it is saved.
                    false
                })
                .on_close(move |_, window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.form_closed(&all, window, cx));
                })
                .child(view.clone())
        });
    }
}

/// Before a form goes that someone filled in.
fn ask_close(items: Rc<[u64]>, shell: WeakEntity<Shell>, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let (shell, items) = (shell.clone(), items.clone());
        let buttons = DialogButtonProps::default()
            .ok_text("Discard")
            .ok_variant(ButtonVariant::Danger);
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title("Discard what you filled in?")
            .button_props(buttons)
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                window.close_all_dialogs(cx);
                let _ = shell.update(cx, |shell, cx| shell.form_closed(&items, window, cx));
                false
            })
    });
}

fn form_of(change: &Change) -> Option<Value> {
    match change {
        Change::Status { form, .. } | Change::Action { form, .. } => form.clone(),
        _ => None,
    }
}

impl MoveForm {
    fn ask(
        &mut self,
        questions: Option<std::sync::Arc<dyn jirst_core::ask::Questions>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state = State::Asking;
        let (item, id) = (self.first(), self.transition.id.clone());
        let asking = ask(questions, move |jira| jira.form(item, &id), cx);
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(fields) => this.show(fields, window, cx),
                    Err(error) => {
                        let text = match error {
                            ApiError::Offline => {
                                "This move asks for more information, and there's no connection"
                                    .into()
                            }
                            ApiError::NotFound => "Jira doesn't allow this move any more".into(),
                            error => why(&error),
                        };
                        this.state = State::Failed(text.into());
                    }
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    fn first(&self) -> u64 {
        self.items.first().copied().unwrap_or_default()
    }

    /// Where its fields are, with what the local copy knows about them.
    fn place(&self, cx: &App) -> Option<FieldPlace> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        shell.field_place(&shell.item(self.first())?, cx)
    }

    /// What the work items have now. `None` when that isn't the same for all of them.
    fn value(items: &[WorkItem], field: &FormField, names: Option<&Names>) -> Option<Value> {
        let mut values = items.iter().map(|item| value_of(item, field, names));
        let first = values.next().unwrap_or_default();
        values.all(|value| value == first).then_some(first)
    }

    fn show(&mut self, fields: Vec<FormField>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place(cx) else {
            return self.state = State::Failed("Jirst can't read this work item".into());
        };
        self.state = State::Ready;
        // A plan can be open by now. This is about Jira.
        let items = self.shell.update(cx, |shell, cx| {
            shell.outside_plan(cx, |shell, _| {
                let items = self.items.iter().filter_map(|item| shell.item(*item));
                items.collect::<Vec<_>>()
            })
        });
        let items = items.unwrap_or_default();
        for field in fields {
            // Jira takes goals in a move and then doesn't have them.
            if !can_edit(&field.kind, place.is_subtask) || field.kind == FieldKind::Goals {
                match field.required {
                    true => self.blocked.push(field.name),
                    false => self.left_out.push(field.name),
                }
                continue;
            }
            let typed = self.typed.form.as_ref().and_then(|it| it.get(&field.id));
            let typed = typed.and_then(|it| still_there(&field.kind, it));
            let was_typed = typed.is_some();
            let start = typed.or_else(|| {
                let shell = self.shell.upgrade();
                let area = shell
                    .as_ref()
                    .map(|shell| shell.read(cx).board_area.read(cx));
                MoveForm::value(&items, &field, area.and_then(BoardArea::names))
            });
            let is_mixed = start.is_none();
            let mut start = start.unwrap_or_default();
            // Someone has to choose again.
            if field.required && still_there(&field.kind, &start).is_none() {
                start = Value::Null;
            }
            let place = place.clone();
            let editor = cx.new(|cx| FieldEditor::new(&field, &start, place, window, cx));
            let typing =
                cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                    FieldEvent::Save(_) => this.send(window, cx),
                    // The dialog asks first when something is filled in.
                    FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                    FieldEvent::Changed => this.changed(cx),
                });
            self._typing.push(typing);
            self.rows.push(Row {
                field,
                editor,
                was_typed,
                is_mixed,
            });
        }
        // The keyboard starts in the first field, unless someone is in the comment already.
        let is_typing = self.comment.as_ref();
        let is_typing = is_typing.is_some_and(|it| it.focus_handle(cx).is_focused(window));
        if is_typing {
            return;
        }
        match (self.blocked.is_empty(), self.rows.first(), &self.comment) {
            (true, Some(row), _) => row.editor.focus_handle(cx).focus(window, cx),
            (true, None, Some(comment)) => comment.focus_handle(cx).focus(window, cx),
            _ => self.cancel.focus(window, cx),
        }
    }

    /// A field says itself what is wrong with it, and when that is over.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.problem.take().is_some() {
            cx.notify();
        }
    }

    /// Whether someone filled in something that isn't anywhere else.
    fn is_changed(&self, cx: &App) -> bool {
        let comment = self.comment.as_ref();
        comment.is_some_and(|it| it.read(cx).is_changed(cx))
            || self
                .rows
                .iter()
                .any(|row| row.editor.read(cx).is_changed(cx))
    }

    fn can_send(&self) -> bool {
        matches!(self.state, State::Ready) && self.blocked.is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        let mut answers = json!({});
        let mut first_wrong = None;
        for row in &self.rows {
            if !row.editor.update(cx, |editor, cx| editor.check(cx)) {
                first_wrong = first_wrong.or(Some(row.editor.clone()));
                continue;
            }
            let editor = row.editor.read(cx);
            // What nobody changed stays out, so it can't undo what someone else did.
            if (row.field.required || row.was_typed || editor.is_changed(cx))
                && let Ok(value) = editor.value(cx)
            {
                answers[&row.field.id] = value;
            }
        }
        if let Some(wrong) = first_wrong {
            return wrong.focus_handle(cx).focus(window, cx);
        }
        if let Some(comment) = &self.comment
            && comment.update(cx, |it, cx| it.needs_choice(window, cx))
        {
            return;
        }
        let comment = self.comment.as_ref().and_then(|it| it.read(cx).comment(cx));
        let shell = self.shell.clone();
        let (item, then) = (self.first(), self.then);
        let save = |shell: &mut Shell, cx: &mut Context<Shell>| match &self.edit {
            Some(edit) => shell.answer(edit, answers, comment, cx),
            None if self.items.len() > 1 => {
                let (items, transition) = (&self.items, &self.transition);
                shell.save_moves(items, transition, answers, comment, then, cx)
            }
            None => {
                let change = shell.move_change(item, &self.transition, Some(answers));
                let change =
                    change.ok_or("This work item is gone, or you can't see it any more")?;
                if self.is_move && matches!(change, Change::Action { .. }) {
                    return Err("It has this status already".into());
                }
                shell.save_edit(item, change, comment, cx)?;
                shell.place(item, then, cx);
                Ok(())
            }
        };
        let saved = shell.update(cx, |shell, cx| shell.outside_plan(cx, save));
        match saved {
            Ok(Ok(())) => {
                window.close_dialog(cx);
                let _ = shell.update(cx, |shell, cx| {
                    let along = self.items.iter();
                    let along = along.filter_map(|item| shell.editing.folded.remove(item));
                    let along: Vec<_> = along.flatten().collect();
                    shell.form_closed(&self.items, window, cx);
                    if !along.is_empty() {
                        shell.outside_plan(cx, |shell, cx| {
                            shell.move_all(along, &[], None, window, cx);
                        });
                    }
                });
            }
            Ok(Err(reason)) => {
                self.problem = Some(format!("This isn't saved. {reason}").into());
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }
}

impl Shell {
    /// Gives an edit other answers, and sends it again.
    fn answer(
        &mut self,
        edit: &Edit,
        answers: Value,
        comment: Option<Change>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(comment) = comment {
            let saved = match self.copy.store.borrow_mut().as_mut() {
                Some(store) => store.add_after(edit.id, comment, Utc::now()),
                None => return Err("Jirst is closing".into()),
            };
            saved.map_err(|error| error.to_string())?;
        }
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.retry_edit(edit.id, Some(answers)),
            None => return Err("Jirst is closing".into()),
        };
        done.map_err(|error| error.to_string())?;
        self.edited(edit.item, older_change(edit), cx);
        Ok(())
    }
}

/// Such as "'Severity' and 'Team'".
fn quoted(names: &[String]) -> String {
    let names: Vec<_> = names.iter().map(|name| format!("'{name}'")).collect();
    match names.as_slice() {
        [all @ .., last] if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        names => names.concat(),
    }
}

impl Render for MoveForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let about = match self.items.len() {
            1 => format!("{} {}", shown_key(&self.key), self.summary),
            count => format!("For {}", work_items(count)),
        };
        let highest = window.viewport_size().height * 0.55;
        let shell = self.shell.upgrade();
        let url = shell.map(|shell| {
            let site = &shell.read(cx).session().credentials.site;
            browse_url(site, &self.key)
        });
        let body = match &self.state {
            State::Asking => note("Asking Jira…", cx),
            State::Failed(text) => problem(text.clone(), cx).into_any_element(),
            State::Ready if !self.blocked.is_empty() => {
                let text = format!("Jirst can't fill in {} yet", quoted(&self.blocked));
                note(text, cx)
            }
            State::Ready => {
                let rows = self.rows.iter().map(|row| {
                    form::field()
                        .label(row.field.name.clone())
                        .required(row.field.required)
                        .when(row.is_mixed, |field| {
                            let id = SharedString::from(format!("mixed-{}", row.field.id));
                            field.description_fn(move |_, _| {
                                let line = div().id(id.clone()).role(gpui_kit::Role::Note);
                                line.aria_label(MIXED).test_support().child(MIXED)
                            })
                        })
                        .child(row.editor.clone())
                });
                let rows: Vec<_> = rows.collect();
                let comment = self
                    .comment
                    .as_ref()
                    .map(|input| form::field().label("Comment").child(input.clone()));
                let left_out = (!self.left_out.is_empty()).then(|| {
                    let text = format!("Not shown here: {}", self.left_out.join(", "));
                    div()
                        .id("left-out")
                        .role(gpui_kit::Role::Note)
                        .aria_label(text.clone())
                        .test_support()
                        .text_xs()
                        .text_color(muted)
                        .child(text)
                });
                let has_comment = self.comment.is_none() && self.typed.comment.is_some();
                let with = has_comment.then(|| {
                    let text = "The comment you wrote with this move goes along";
                    div().text_xs().text_color(muted).child(text)
                });
                let fields = v_flex()
                    .id("fields")
                    .max_h(highest)
                    .gap_4()
                    // Room for the focus rings, which would be cut off.
                    .p_1()
                    .child(form::v_form().children(rows).children(comment))
                    .children(with)
                    .children(left_out)
                    .overflow_y_scrollbar();
                div().m_neg_1().child(fields).into_any_element()
            }
        };
        let is_failed = matches!(self.state, State::Failed(_));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .track_focus(&self.cancel)
            .on_click(cx.listener(|this, _, window, cx| {
                window.close_dialog(cx);
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.form_closed(&this.items, window, cx);
                });
            }));
        let again = Button::new("ask-again")
            .label("Try again")
            .on_click(cx.listener(|this, _, window, cx| {
                // This button goes away while Jira is asked.
                this.cancel.focus(window, cx);
                let shell = this.shell.upgrade();
                let questions = shell.and_then(|it| it.read(cx).editing.questions.clone());
                this.ask(questions, window, cx);
            }));
        let is_blocked = matches!(self.state, State::Ready) && !self.blocked.is_empty();
        let in_browser = url
            .filter(|_| is_blocked)
            .map(|url| h_flex().child(web_link("open-in-browser", "Open in browser", url)));
        let send = Button::new("send-form")
            .primary()
            .label(self.transition.name.clone())
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(
                clamped("about", about.clone(), 2)
                    .role(gpui_kit::Role::Note)
                    .aria_label(about)
                    .test_support()
                    .text_sm()
                    .text_color(muted),
            )
            .child(body)
            .children(self.problem.clone().map(|text| problem(text, cx)))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .when(is_blocked, |line| line.gap_4())
                    .child(cancel)
                    .when(is_failed, |line| line.child(again))
                    .children(in_browser)
                    .when(self.can_send(), |line| line.child(send)),
            )
    }
}
