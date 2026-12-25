//! The form of a move that asks for more information.

use std::{collections::HashSet, rc::Rc};

use chrono::{DateTime, Local, NaiveDateTime, SecondsFormat, TimeZone, Utc, Weekday};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, IndexPath, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        calendar::Date,
        combobox::{Combobox, ComboboxState},
        date_picker::{self, DatePicker, DatePickerState},
        dialog::{DialogButtonProps, DialogEntrance},
        form, h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        link::Link,
        list::ListState,
        popover::Popover,
        scroll::ScrollableElement,
        searchable_list::{SearchableListItem, SearchableVec},
        select::{Select, SelectState},
        time_field::TimePrecision,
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
    edits::{Change, Edit, EditState, Person, Place, Transition},
    facts::Named,
};
use serde_json::{Value, json};

use super::{LIST, ask, assignee, assignee::People, pending::clamped, status, status_change, why};
use crate::{
    board::{BoardArea, card::browse_url},
    shell::Shell,
    theme::ActiveRoles,
    ui::{name as cut_off, person, problem, wrong, wrong_control},
};

/// From this many choices, there is a field to search them.
const MANY: usize = 10;

/// Something to choose in a form.
#[derive(Clone)]
struct Pick {
    id: String,
    name: SharedString,
}

impl SearchableListItem for Pick {
    type Value = String;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &String {
        &self.id
    }
}

type Picks = SearchableVec<Pick>;

/// What a field is filled in with.
enum Control {
    One(Entity<SelectState<Picks>>),
    Some(Entity<ComboboxState<Picks>>),
    Line(Entity<InputState>),
    Number(Entity<InputState>),
    Labels(Entity<InputState>),
    Long {
        input: Entity<TextareaState>,
        /// Goes back as it came, unless someone changes the text.
        was: (SharedString, Value),
    },
    Day(Entity<DatePickerState>),
    Time {
        picker: Entity<DatePickerState>,
        /// Jira's time has seconds, and the picker has none.
        was: (date_picker::DateTime, Value),
    },
    Who {
        chosen: Option<Person>,
        /// While it is open.
        list: Option<Entity<ListState<People>>>,
        button: FocusHandle,
    },
}

struct Row {
    field: FormField,
    control: Control,
    /// What the work item has now, as Jira takes it.
    before: Value,
    /// What the form filled in. `None` when that wasn't right.
    start: Option<Value>,
    wrong: Option<SharedString>,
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
    /// The fields of the work item.
    now: Value,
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

fn iso_date(text: &str) -> Date {
    Date::Single(text.get(..10).and_then(|day| day.parse().ok()))
}

fn local_time(raw: &Value) -> date_picker::DateTime {
    let time = raw.as_str().and_then(|text| {
        let time = DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z");
        time.or_else(|_| DateTime::parse_from_rfc3339(text)).ok()
    });
    let time = time.map(|time| time.with_timezone(&Local).format("%Y-%m-%dT%H:%M:00"));
    date_picker::DateTime::Single(time.and_then(|time| time.to_string().parse().ok()))
}

/// The value of a field as Jira takes it, from how Jira gives it. `null` when it is empty.
fn as_taken(kind: &FieldKind, raw: &Value) -> Value {
    let id = |value: &Value| match value["id"].as_str() {
        Some(id) => json!({"id": id}),
        None => Value::Null,
    };
    match kind {
        FieldKind::Choice(_) => id(raw),
        FieldKind::Choices(_) | FieldKind::Versions(_) | FieldKind::Components(_) => {
            let all = raw.as_array().into_iter().flatten();
            Value::Array(all.map(id).filter(|it| !it.is_null()).collect())
        }
        FieldKind::Labels if !raw.is_array() => json!([]),
        FieldKind::Person => match raw["accountId"].as_str() {
            Some(id) => json!({"accountId": id}),
            None => Value::Null,
        },
        FieldKind::Text | FieldKind::Url => match raw.as_str().unwrap_or_default().trim() {
            "" => Value::Null,
            text => json!(text),
        },
        _ => raw.clone(),
    }
}

/// Lines up with the rest of the form.
fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .mx_neg_3()
        .child(super::note(text, cx))
        .into_any_element()
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(all) => all.is_empty(),
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

fn is_same(kind: &FieldKind, a: &Value, b: &Value) -> bool {
    match kind {
        FieldKind::LongText => adf::same(a, b),
        FieldKind::Number => a.as_f64() == b.as_f64(),
        FieldKind::Choices(_) | FieldKind::Versions(_) | FieldKind::Components(_) => {
            let ids = |all: &Value| -> HashSet<String> {
                let all = all.as_array().into_iter().flatten();
                all.filter_map(|it| Some(it["id"].as_str()?.to_string()))
                    .collect()
            };
            ids(a) == ids(b)
        }
        _ => a == b,
    }
}

fn picks(all: &[Named]) -> Picks {
    let all = all.iter().map(|it| Pick {
        id: it.id.to_string(),
        name: it.name.to_string().into(),
    });
    SearchableVec::new(all.collect::<Vec<_>>())
}

fn place_in(all: &[Named], value: &Value) -> Option<IndexPath> {
    let id = value["id"].as_str()?;
    let at = all.iter().position(|it| *it.id == *id)?;
    Some(IndexPath::default().row(at))
}

/// Adds what the work item has now but can't be chosen any more, such as an archived version.
/// Without it, the form would take that away. For one required choice, someone has to choose
/// again.
fn keep_chosen(field: &mut FormField, now: &Value) {
    let (all, now) = match &mut field.kind {
        FieldKind::Choice(all) if !field.required => (all, std::slice::from_ref(now)),
        FieldKind::Choices(all) | FieldKind::Versions(all) | FieldKind::Components(all) => {
            (all, now.as_array().map_or(&[][..], |it| it))
        }
        _ => return,
    };
    for it in now {
        let name = it["name"].as_str().or(it["value"].as_str());
        if let Some((id, name)) = it["id"].as_str().zip(name)
            && !all.iter().any(|it| *it.id == *id)
        {
            let (id, name) = (id.into(), name.into());
            all.push(Named { id, name });
        }
    }
}

/// Earlier answers, without what can't be chosen any more.
fn still_there(kind: &FieldKind, answer: &Value) -> Option<Value> {
    match kind {
        FieldKind::Choice(all) if !answer.is_null() => {
            place_in(all, answer).map(|_| answer.clone())
        }
        FieldKind::Choices(all) | FieldKind::Versions(all) | FieldKind::Components(all) => {
            let left = answer.as_array().into_iter().flatten();
            let left = left.filter(|it| place_in(all, it).is_some());
            Some(left.cloned().collect())
        }
        _ => Some(answer.clone()),
    }
}

/// A number as people here write it too, with a comma. In "1,000" it can mean two things.
pub(super) fn number(text: &str) -> Option<f64> {
    let after = text.trim().split_once(',').map(|(_, after)| after);
    if after.is_some_and(|it| it.len() == 3) {
        return None;
    }
    let number: f64 = text.trim().replace(',', ".").parse().ok()?;
    number.is_finite().then_some(number)
}

impl Control {
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.handle(cx).focus(window, cx);
    }

    fn handle(&self, cx: &App) -> FocusHandle {
        match self {
            Control::One(it) => it.focus_handle(cx),
            Control::Some(it) => it.focus_handle(cx),
            Control::Line(it) | Control::Number(it) | Control::Labels(it) => it.focus_handle(cx),
            Control::Long { input, .. } => input.focus_handle(cx),
            Control::Day(it) | Control::Time { picker: it, .. } => it.focus_handle(cx),
            Control::Who { button, .. } => button.clone(),
        }
    }

    /// What is filled in, as Jira takes it, or what is wrong with it.
    fn value(&self, cx: &App) -> Result<Value, &'static str> {
        Ok(match self {
            Control::One(it) => match it.read(cx).selected_value() {
                Some(id) => json!({"id": id}),
                None => Value::Null,
            },
            Control::Some(it) => {
                let ids = it.read(cx).selected_values().into_iter();
                Value::Array(ids.map(|id| json!({"id": id})).collect())
            }
            Control::Line(it) => match it.read(cx).value().trim() {
                "" => Value::Null,
                text => json!(text),
            },
            Control::Number(it) => match it.read(cx).value().trim() {
                "" => Value::Null,
                text => json!(number(text).ok_or("Type a number, such as 3 or 2.5")?),
            },
            Control::Labels(it) => {
                let text = it.read(cx).value();
                json!(text.split_whitespace().collect::<Vec<_>>())
            }
            Control::Long { input, was } => {
                let text = input.read(cx).value();
                match text.trim() {
                    _ if text == was.0 => was.1.clone(),
                    "" => Value::Null,
                    text => adf::from_markdown(text),
                }
            }
            Control::Day(it) => match it.read(cx).date() {
                Date::Single(Some(day)) => json!(day.to_string()),
                _ => Value::Null,
            },
            Control::Time { picker, was } => {
                let time = picker.read(cx).date_time();
                match time {
                    _ if time == was.0 => was.1.clone(),
                    date_picker::DateTime::Single(Some(time)) => {
                        let time = time.to_string();
                        let time = NaiveDateTime::parse_from_str(&time, "%Y-%m-%dT%H:%M:%S");
                        let time = time
                            .ok()
                            .and_then(|it| Local.from_local_datetime(&it).earliest());
                        let time = time.ok_or("The clock skips this time. Choose another")?;
                        // Jira takes no colon in the time zone.
                        let time = time.to_rfc3339_opts(SecondsFormat::Millis, false);
                        let (rest, minutes) = time.rsplit_once(':').unwrap_or((&time, ""));
                        json!(format!("{rest}{minutes}"))
                    }
                    _ => Value::Null,
                }
            }
            Control::Who { chosen, .. } => match chosen {
                Some(it) => json!({"accountId": it.id}),
                None => Value::Null,
            },
        })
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
                now: now.fields,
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

    fn show(&mut self, fields: Vec<FormField>, window: &mut Window, cx: &mut Context<Self>) {
        self.state = State::Ready;
        for mut field in fields {
            let now = &self.now[&field.id];
            keep_chosen(&mut field, now);
            let before = as_taken(&field.kind, now);
            let typed = self.typed.form.as_ref().and_then(|it| it.get(&field.id));
            let typed = typed.and_then(|it| still_there(&field.kind, it));
            let start = typed.unwrap_or_else(|| before.clone());
            match self.control(&field, start, window, cx) {
                Some(control) => self.rows.push(Row {
                    field,
                    start: control.value(cx).ok(),
                    control,
                    before,
                    wrong: None,
                }),
                None if field.required => self.blocked.push(field.name),
                None => self.left_out.push(field.name),
            }
        }
        // The keyboard starts in the first field, unless someone is in the comment already.
        let is_typing = self.comment.as_ref();
        let is_typing = is_typing.is_some_and(|it| it.focus_handle(cx).is_focused(window));
        if is_typing {
            return;
        }
        match (self.blocked.is_empty(), self.rows.first(), &self.comment) {
            (true, Some(row), _) => row.control.focus(window, cx),
            (true, None, Some(comment)) => comment.focus_handle(cx).focus(window, cx),
            _ => self.cancel.focus(window, cx),
        }
    }

    /// `None` when Jirst can't show the field.
    fn control(
        &mut self,
        field: &FormField,
        start: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Control> {
        let mut line = |text: String, hint: &'static str| {
            let input = cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(text)
            });
            let typing = cx.subscribe(&input, |this: &mut Self, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.check_again(cx);
                }
            });
            self._typing.push(typing);
            input
        };
        Some(match &field.kind {
            FieldKind::Choice(all) => {
                let (at, many) = (place_in(all, &start), all.len() >= MANY);
                let all = picks(all);
                let select = cx.new(|cx| SelectState::new(all, at, window, cx).searchable(many));
                self._typing
                    .push(cx.observe(&select, |this, _, cx| this.check_again(cx)));
                Control::One(select)
            }
            FieldKind::Choices(all) | FieldKind::Versions(all) | FieldKind::Components(all) => {
                let chosen = start.as_array().into_iter().flatten();
                let chosen = chosen.filter_map(|it| place_in(all, it)).collect();
                let many = all.len() >= MANY;
                let all = picks(all);
                let box_ = cx.new(|cx| {
                    let state = ComboboxState::new(all, chosen, window, cx);
                    state.multiple(true).searchable(many)
                });
                self._typing
                    .push(cx.observe(&box_, |this, _, cx| this.check_again(cx)));
                Control::Some(box_)
            }
            FieldKind::Person => {
                let id = start["accountId"].as_str();
                let now = Person::of(&self.now[&field.id]);
                let shell = self.shell.upgrade()?;
                let known = || {
                    let area = shell.read(cx).board_area.read(cx);
                    let space = self.key.rsplit_once('-')?.0;
                    let mut all = area.people_in(space).into_iter();
                    all.find(|it| Some(&*it.id) == id)
                };
                let chosen = now
                    .filter(|it| Some(&*it.id) == id)
                    .or_else(known)
                    .or_else(|| {
                        let id = id?.to_string();
                        // Only possible when someone filled it in before, from Jira's answer.
                        let name = "The person you chose".into();
                        let email = None;
                        Some(Person { id, name, email })
                    });
                Control::Who {
                    chosen,
                    list: None,
                    button: cx.focus_handle(),
                }
            }
            FieldKind::Text | FieldKind::Url => {
                Control::Line(line(start.as_str().unwrap_or_default().into(), ""))
            }
            FieldKind::Number => {
                let text = start.as_f64().map(|it| it.to_string());
                Control::Number(line(text.unwrap_or_default(), ""))
            }
            FieldKind::Labels => {
                let all = start.as_array().into_iter().flatten();
                let all: Vec<&str> = all.filter_map(Value::as_str).collect();
                Control::Labels(line(all.join(" "), "Separate labels with a space"))
            }
            FieldKind::LongText => {
                let text = match is_empty(&start) {
                    true => String::new(),
                    // Something would get lost.
                    false => adf::to_markdown(&start)?,
                };
                let input = cx.new(|cx| {
                    let input = TextareaState::new(window, cx).auto_grow(3, 8);
                    input.default_value(text.clone())
                });
                self.send_with_ctrl_enter(&input, window, cx);
                Control::Long {
                    input,
                    was: (text.into(), start),
                }
            }
            FieldKind::Date => {
                let start = iso_date(start.as_str().unwrap_or_default());
                Control::Day(self.picker(false, window, cx, |picker, window, cx| {
                    picker.set_date(start, window, cx);
                }))
            }
            FieldKind::DateTime => {
                let time = local_time(&start);
                let picker = self.picker(true, window, cx, |picker, window, cx| {
                    picker.set_date_time(time, window, cx);
                });
                Control::Time {
                    picker,
                    was: (time, start),
                }
            }
            // Nothing to fill these in with yet.
            _ => return None,
        })
    }

    fn picker(
        &mut self,
        has_time: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        fill: impl FnOnce(&mut DatePickerState, &mut Window, &mut Context<DatePickerState>),
    ) -> Entity<DatePickerState> {
        let first = self.shell.upgrade().and_then(|shell| {
            let store = shell.read(cx).copy.store.borrow();
            store.as_ref()?.week_start().ok()?
        });
        let first = first.unwrap_or(Weekday::Mon).num_days_from_monday();
        let picker = cx.new(|cx| {
            let picker = DatePickerState::new(window, cx);
            let picker = match has_time {
                true => picker
                    .time_precision(TimePrecision::Minute)
                    .date_format("%Y-%m-%d %H:%M"),
                false => picker.date_format("%Y-%m-%d"),
            };
            // The first day of 2024 was a Monday.
            let mut picker = match iso_date(&format!("2024-01-0{}", first + 1)) {
                Date::Single(Some(day)) => picker.first_day_of_week(day.weekday()),
                _ => picker,
            };
            fill(&mut picker, window, cx);
            picker
        });
        self._typing
            .push(cx.observe(&picker, |this, _, cx| this.check_again(cx)));
        picker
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
            InputEvent::Change => this.check_again(cx),
            _ => {}
        });
        self._typing.push(typing);
    }

    fn check(row: &Row, cx: &App) -> Result<Value, SharedString> {
        let value = row.control.value(cx)?;
        match (row.field.required && is_empty(&value), &row.control) {
            (false, _) => Ok(value),
            (true, Control::One(_) | Control::Who { .. }) => Err("Choose one".into()),
            (true, Control::Some(_)) => Err("Choose at least one".into()),
            (true, Control::Day(_) | Control::Time { .. }) => Err("Choose a date".into()),
            (true, _) => Err("Fill this in".into()),
        }
    }

    /// What was wrong goes away as soon as it is right.
    fn check_again(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.problem.take().is_some();
        for row in self.rows.iter_mut().filter(|row| row.wrong.is_some()) {
            let wrong = MoveForm::check(row, cx).err();
            changed |= wrong != row.wrong;
            row.wrong = wrong;
        }
        if changed {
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
                .any(|row| row.control.value(cx).ok() != row.start)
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
        for (at, row) in self.rows.iter_mut().enumerate() {
            match MoveForm::check(row, cx) {
                Ok(value) => {
                    row.wrong = None;
                    // What nobody changed stays out, so it can't undo what someone else did.
                    if row.field.required || !is_same(&row.field.kind, &value, &row.before) {
                        answers[&row.field.id] = value;
                    }
                }
                Err(wrong) => {
                    row.wrong = Some(wrong);
                    first_wrong = first_wrong.or(Some(at));
                }
            }
        }
        cx.notify();
        if let Some(at) = first_wrong {
            return self.rows[at].control.focus(window, cx);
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

    fn row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> form::Field {
        let row = &self.rows[at];
        let id = SharedString::from(format!("field-{}", row.field.id));
        let name = SharedString::from(row.field.name.clone());
        let is_optional = !row.field.required;
        // For a screen reader, which doesn't get the star and the line below the field.
        let mut label = row.field.name.clone();
        label += if is_optional { "" } else { ", required" };
        if let Some(wrong) = &row.wrong {
            label += &format!(". {wrong}");
        }
        let label = SharedString::from(label);
        let line = |input: &Entity<InputState>| {
            let control = Input::new(input).id(id.clone()).aria_label(label.clone());
            match row.wrong {
                Some(_) => {
                    let is_focused = input.focus_handle(cx).is_focused(window);
                    wrong(control, is_focused, cx).into_any_element()
                }
                None => control.into_any_element(),
            }
        };
        let control = match &row.control {
            Control::One(it) => Select::new(it)
                .id(id)
                .accessibility_label(label.clone())
                .placeholder("Choose")
                .cleanable(is_optional)
                .into_any_element(),
            Control::Some(it) => div()
                .id(id)
                .role(gpui_kit::Role::Group)
                .aria_label(label)
                .test_support()
                .child(
                    Combobox::new(it)
                        .placeholder("Choose")
                        .cleanable(is_optional),
                )
                .into_any_element(),
            Control::Line(it) | Control::Number(it) | Control::Labels(it) => line(it),
            Control::Long { input, .. } => Textarea::new(input)
                .accessibility_id(id)
                .aria_label(label.clone())
                .into_any_element(),
            Control::Day(it) | Control::Time { picker: it, .. } => {
                let has_time = matches!(row.control, Control::Time { .. });
                let hint = if has_time {
                    "Choose a date and time"
                } else {
                    "Choose a date"
                };
                DatePicker::new(it)
                    .accessibility_label(label.clone())
                    .placeholder(hint)
                    .cleanable(is_optional)
                    .into_any_element()
            }
            Control::Who {
                chosen,
                list,
                button,
            } => self.who(id, &label, chosen, (at, list), button, cx),
        };
        let has_edge = matches!(
            row.control,
            Control::Line(_) | Control::Number(_) | Control::Labels(_)
        );
        let control = match row.wrong.is_some() && !has_edge {
            true => {
                let is_focused = row.control.handle(cx).contains_focused(window, cx);
                wrong_control(control, is_focused, cx).into_any_element()
            }
            false => control,
        };
        form::field()
            .label(name)
            .required(row.field.required)
            .child(control)
            .when_some(row.wrong.clone(), |field, wrong| field.error(wrong))
    }

    fn who(
        &self,
        id: SharedString,
        label: &str,
        chosen: &Option<Person>,
        (at, list): (usize, &Option<Entity<ListState<People>>>),
        button: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = chosen
            .as_ref()
            .map(|it| SharedString::from(it.name.clone()));
        let text = name.clone().unwrap_or("Nobody".into());
        let label = format!("{label}: {text}");
        let trigger = Button::new(id.clone())
            .track_focus(button)
            .w_full()
            .px_2()
            .accessibility_label(label)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .min_w_0()
                    .child(person(name, cx))
                    .child(div().flex_1().min_w_0().child(cut_off("person", text)))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .small()
                            .text_color(cx.roles().text_muted),
                    ),
            );
        let popover = Popover::new(SharedString::from(format!("{id}-list")))
            .p_0()
            .open(list.is_some())
            .on_open_change(cx.listener(move |this, open: &bool, window, cx| {
                this.open_people(at, *open, window, cx);
            }))
            .trigger(trigger);
        let Some(list) = list.clone() else {
            return popover.into_any_element();
        };
        popover
            .track_focus(&list.focus_handle(cx))
            .content(move |_, _, cx| div().w(LIST).child(assignee::menu(&list, None, cx)))
            .into_any_element()
    }

    fn open_people(&mut self, at: usize, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let key = self.key.clone();
        let Control::Who {
            chosen,
            list,
            button,
        } = &mut self.rows[at].control
        else {
            return;
        };
        if !open {
            if list.take().is_some() {
                button.focus(window, cx);
            }
            return cx.notify();
        }
        let current = chosen.as_ref().map(|it| it.id.clone());
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let choose = Rc::new(
            move |who: Option<Person>, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Control::Who { chosen, .. } = &mut this.rows[at].control {
                        *chosen = who;
                    }
                    this.open_people(at, false, window, cx);
                    this.check_again(cx);
                });
            },
        );
        let people = shell.update(cx, |shell, cx| {
            People::list(shell, key, current, choose, window, cx)
        });
        people.focus_handle(cx).focus(window, cx);
        *list = Some(people);
        cx.notify();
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
                let rows = (0..self.rows.len()).map(|at| self.row(at, window, cx));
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
