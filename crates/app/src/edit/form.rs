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
        input::{InputEvent, Textarea, TextareaState},
        link::Link,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    api::ApiError,
    ask::{FieldKind, FormField},
    edits::{Change, Edit, EditState, Place, Transition},
    facts::Named,
};
use serde_json::{Value, json};

use super::{ask, status, status_change, why};
use crate::{
    board::{BoardArea, card::browse_url},
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, can_edit, value_of},
    shell::Shell,
    theme::ActiveRoles,
    ui::{clamped, problem},
};

struct Row {
    field: FormField,
    editor: Entity<FieldEditor>,
    /// Filled in before, for a move that Jira refused.
    was_typed: bool,
}

enum State {
    Asking,
    /// Why there is no form.
    Failed(SharedString),
    Ready,
}

/// What someone filled in before, for a move that Jira refused.
#[derive(Clone, Default)]
struct Typed {
    form: Option<Value>,
    comment: String,
}

pub struct MoveForm {
    shell: WeakEntity<Shell>,
    item: u64,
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
    /// Not for a service space, because the customer would see it.
    comment: Option<Entity<TextareaState>>,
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
            item,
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
            item,
            transition,
            None,
            Some(edit.clone()),
            typed,
            window,
            cx,
        );
    }

    /// The text of the comment that goes with a move.
    fn comment_with(&self, id: i64) -> String {
        let mut edits = self.editing.edits.iter();
        let body = edits.find_map(|edit| match &edit.change {
            Change::AddComment { body } if edit.after.contains(&id) => Some(body),
            _ => None,
        });
        body.map(|body| adf::to_markdown(body).unwrap_or_else(|| adf::plain(body)))
            .unwrap_or_default()
    }

    fn is_service_space(&self, key: &str) -> bool {
        let space = self.spaces().iter().find(|it| it.json["key"] == *key);
        // One we don't know can be a service space.
        space.is_none_or(|it| it.json["projectTypeKey"] == "service_desk")
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "only the two functions above call it"
    )]
    fn open_form(
        &mut self,
        item: u64,
        transition: Transition,
        then: Option<Place>,
        edit: Option<Edit>,
        typed: Typed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.item(item) else { return };
        // The comment of an edit that waits is an edit of its own already.
        let has_comment = edit.is_some() && !typed.comment.is_empty();
        let takes_comment = !has_comment && !self.is_service_space(&now.space_key);
        let change = self.move_change(item, &transition, None);
        let is_move = matches!(change, Some(Change::Status { .. }));
        let shell = cx.weak_entity();
        let title: SharedString = transition.name.clone().into();
        let view = cx.new(|cx| {
            let comment = takes_comment.then(|| {
                let text = typed.comment.clone();
                cx.new(|cx| {
                    let input = TextareaState::new(window, cx).auto_grow(3, 8);
                    input.default_value(text)
                })
            });
            let mut form = MoveForm {
                shell,
                item,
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
            if let Some(comment) = form.comment.clone() {
                form.send_with_ctrl_enter(&comment, window, cx);
            }
            form
        });
        view.update(cx, |form, cx| {
            form.ask(self.editing.questions.clone(), window, cx);
        });
        let area = self.board_area.downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (form, closing) = (view.clone(), view.clone());
            let (area, leaving) = (area.clone(), area.clone());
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
                        ask_close(item, leaving.clone(), window, cx);
                    }
                    !is_changed
                })
                .on_ok(move |_, window, cx| {
                    form.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when it is saved.
                    false
                })
                .on_close(move |_, _, cx| {
                    let _ = area.update(cx, |area, cx| area.put_back(item, cx));
                })
                .child(view.clone())
        });
    }
}

/// Before a form goes that someone filled in.
fn ask_close(item: u64, area: WeakEntity<BoardArea>, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let area = area.clone();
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
                let _ = area.update(cx, |area, cx| area.put_back(item, cx));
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
        let (item, id) = (self.item, self.transition.id.clone());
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

    /// Where its fields are, with what the local copy knows about them.
    fn place(&self, cx: &App) -> Option<FieldPlace> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let form = FormOf::of(&shell.item(self.item)?)?;
        let known = Known {
            copy: &shell.copy,
            board_area: &shell.board_area,
            me: shell.me(),
            questions: shell.editing.questions.clone(),
        };
        Some(FieldPlace {
            help: Rc::new(Help::read(known, &form, Rc::default(), cx)),
            is_subtask: form.is_subtask(shell.board_area.read(cx)),
            space: form.space,
            space_key: form.space_key,
            item: Some(self.key.clone()),
            in_panel: false,
            estimate_of: None,
        })
    }

    /// What the work item has now.
    fn value(&self, field: &FormField, cx: &App) -> Value {
        let shell = self.shell.upgrade();
        let shell = shell.as_ref().map(|shell| shell.read(cx));
        let item = shell.and_then(|shell| shell.item(self.item));
        let names = shell.and_then(|shell| shell.board_area.read(cx).names());
        item.map_or(Value::Null, |item| value_of(&item, field, names))
    }

    fn show(&mut self, fields: Vec<FormField>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place(cx) else {
            return self.state = State::Failed("Jirst can't read this work item".into());
        };
        self.state = State::Ready;
        for field in fields {
            if !can_edit(&field.kind, place.is_subtask) {
                match field.required {
                    true => self.blocked.push(field.name),
                    false => self.left_out.push(field.name),
                }
                continue;
            }
            let typed = self.typed.form.as_ref().and_then(|it| it.get(&field.id));
            let typed = typed.and_then(|it| still_there(&field.kind, it));
            let was_typed = typed.is_some();
            let mut start = typed.unwrap_or_else(|| self.value(&field, cx));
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

    fn send_with_ctrl_enter(
        &mut self,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typing = cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: true, ..
            } => this.send(window, cx),
            InputEvent::Change => this.changed(cx),
            _ => {}
        });
        self._typing.push(typing);
    }

    /// A field says itself what is wrong with it, and when that is over.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.problem.take().is_some() {
            cx.notify();
        }
    }

    /// Whether someone filled in something that isn't anywhere else.
    fn is_changed(&self, cx: &App) -> bool {
        let comment = self.comment.as_ref().map(|it| it.read(cx).value());
        comment.is_some_and(|it| *it != *self.typed.comment)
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
        let comment = self.comment.as_ref().map(|it| it.read(cx).value());
        let comment = comment.filter(|it| !it.trim().is_empty());
        let comment = comment.map(|it| adf::from_markdown(it.trim()));
        let shell = self.shell.clone();
        let (item, then) = (self.item, self.then);
        let saved = shell.update(cx, |shell, cx| match &self.edit {
            Some(edit) => shell.answer(edit, answers, comment, cx),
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
        });
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => self.problem = Some(format!("This isn't saved. {reason}").into()),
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
        comment: Option<Value>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(body) = comment {
            let saved = match self.copy.store.borrow_mut().as_mut() {
                Some(store) => store.add_after(edit.id, Change::AddComment { body }, Utc::now()),
                None => return Err("Jirst is closing".into()),
            };
            saved.map_err(|error| error.to_string())?;
        }
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.retry_edit(edit.id, Some(answers)),
            None => return Err("Jirst is closing".into()),
        };
        done.map_err(|error| error.to_string())?;
        self.edited(edit.item, status_change(edit), cx);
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
        let about = format!("{} {}", self.key, self.summary);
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
                        .child(row.editor.clone())
                });
                let rows: Vec<_> = rows.collect();
                let comment = self.comment.as_ref().map(|input| {
                    form::field()
                        .label("Comment")
                        .child(Textarea::new(input).aria_label("Comment"))
                });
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
                let has_comment = self.comment.is_none() && !self.typed.comment.is_empty();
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
                    let area = &shell.board_area;
                    area.update(cx, |area, cx| area.put_back(this.item, cx));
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
        let in_browser = url.filter(|_| is_blocked).map(|url| {
            let link = Link::new("link").href(url).child("Open in browser");
            let link = div().id("open-in-browser").text_sm().child(link);
            link.test_support()
        });
        let send = Button::new("send-form")
            .primary()
            .label(self.transition.name.clone())
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(clamped("about", about, 2).text_sm().text_color(muted))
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
