//! A form or a question about a version, filter or something like it, in a dialog that waits for
//! Jira.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Role, SharedString,
    Window,
    base::TestSupportExt,
    component::{
        form,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    edits::Person,
    facts::Named,
    site_changes::{SiteChange, VersionForm},
};
use serde_json::{Value, json};

use crate::{
    fields::{FieldEditor, FieldEvent, FieldPlace, Help},
    filters::share::{Known, Shares, SharesChanged, Sharing},
    shell::Shell,
    theme::ActiveRoles,
    ui::{wrong, wrong_control},
    waiting_dialog::WaitingDialog,
};

/// Such as "Fill this in".
const EMPTY: &str = "Fill this in";

#[derive(Clone)]
pub enum Kind {
    Line,
    /// On several lines.
    Text,
    Field(FieldKind),
    /// Who can see or change it.
    Shares(Rc<Sharing>),
}

/// One field of the form.
#[derive(Clone)]
pub struct Row {
    /// As Jira calls it, so what it says about this field is shown here.
    pub name: &'static str,
    /// What our own form calls it.
    pub own: &'static str,
    pub label: SharedString,
    pub required: bool,
    pub kind: Kind,
    pub value: Value,
}

impl Row {
    pub fn line(name: &'static str, label: &'static str, value: &str) -> Row {
        Row {
            name,
            own: name,
            label: label.into(),
            required: true,
            kind: Kind::Line,
            value: value.into(),
        }
    }

    pub fn date(name: &'static str, own: &'static str, label: &'static str, value: Value) -> Row {
        Row {
            own,
            required: false,
            kind: Kind::Field(FieldKind::Date),
            value,
            ..Row::line(name, label, "")
        }
    }

    /// One of these, which starts at the first.
    pub fn choice(name: &'static str, label: impl Into<SharedString>, all: Vec<Named>) -> Row {
        let first = all.first();
        let value = first.map(|it| json!({"id": &*it.id, "name": &*it.name}));
        Row {
            label: label.into(),
            value: value.unwrap_or_default(),
            kind: Kind::Field(FieldKind::Choice(all)),
            ..Row::line(name, "", "")
        }
    }
}

/// What someone filled in, by the name of the field.
pub type Values = HashMap<&'static str, Value>;

pub fn text(values: &Values, name: &str) -> String {
    let value = values.get(name).and_then(Value::as_str);
    value.unwrap_or_default().trim().into()
}

/// What was chosen, unless it is the first choice: that one has no id.
pub fn chosen(values: &Values, name: &str) -> Option<String> {
    let id = values.get(name)?["id"].as_str()?;
    (!id.is_empty()).then(|| id.into())
}

/// The fields of a version, for a new one or to change one.
pub fn version_rows(form: &VersionForm) -> Vec<Row> {
    let driver = form.driver.as_ref().map(Person::json);
    vec![
        Row::line("name", "Name", &form.name),
        Row::date("startDate", "start", "Start date", json!(form.start)),
        Row::date(
            "releaseDate",
            "release",
            "Release date",
            json!(form.release),
        ),
        Row {
            required: false,
            kind: Kind::Field(FieldKind::Person),
            value: driver.unwrap_or_default(),
            ..Row::line("driver", "Driver", "")
        },
        Row {
            required: false,
            kind: Kind::Text,
            ..Row::line("description", "Description", &form.description)
        },
    ]
}

pub fn version_form(values: &Values) -> VersionForm {
    let date = |name: &str| text(values, name).parse().ok();
    VersionForm {
        name: text(values, "name"),
        description: text(values, "description"),
        start: date("startDate"),
        release: date("releaseDate"),
        driver: values.get("driver").and_then(Person::of),
    }
}

pub struct Form {
    pub title: String,
    pub button: &'static str,
    pub is_danger: bool,
    /// Above the fields.
    pub about: Option<String>,
    pub rows: Vec<Row>,
}

/// After someone changed this field, what other fields become.
pub type Follows = dyn Fn(&'static str, &Values) -> Vec<(&'static str, Value)>;

#[derive(Clone)]
pub(crate) enum Control {
    Line(Entity<InputState>),
    Text(Entity<TextareaState>),
    Field(Entity<FieldEditor>),
    Shares(Entity<Shares>),
}

/// A field with its input.
#[derive(Clone)]
pub(crate) struct Filled {
    row: Row,
    control: Control,
}

impl Filled {
    pub(crate) fn new(row: Row, place: &FieldPlace, window: &mut Window, cx: &mut App) -> Filled {
        let start = row.value.as_str().unwrap_or_default().to_string();
        let control = match &row.kind {
            Kind::Line => {
                Control::Line(cx.new(|cx| InputState::new(window, cx).default_value(start)))
            }
            Kind::Text => Control::Text(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .default_value(start)
            })),
            Kind::Field(kind) => {
                let field = FormField {
                    id: row.name.into(),
                    name: row.label.to_string(),
                    required: row.required,
                    kind: kind.clone(),
                    default: None,
                    operations: Vec::new(),
                };
                let editor = |cx: &mut Context<FieldEditor>| {
                    FieldEditor::new(&field, &row.value, place.clone(), window, cx)
                };
                Control::Field(cx.new(editor))
            }
            Kind::Shares(sharing) => {
                let shares = Shares::new(sharing.clone(), place.help.questions.clone(), cx);
                Control::Shares(shares)
            }
        };
        Filled { row, control }
    }

    pub(crate) fn focus(&self, cx: &App) -> FocusHandle {
        match &self.control {
            Control::Line(input) => input.focus_handle(cx),
            Control::Text(input) => input.focus_handle(cx),
            Control::Field(editor) => editor.focus_handle(cx),
            Control::Shares(shares) => shares.focus_handle(cx),
        }
    }

    pub(crate) fn is_changed(&self, cx: &App) -> bool {
        let start = self.row.value.as_str().unwrap_or_default();
        match &self.control {
            Control::Line(input) => input.read(cx).value().trim() != start.trim(),
            Control::Text(input) => input.read(cx).value().trim() != start.trim(),
            Control::Field(editor) => editor.read(cx).is_changed(cx),
            Control::Shares(shares) => shares.read(cx).is_changed(),
        }
    }

    /// `Err` when it can't be sent. A field of its own says why itself.
    pub(crate) fn value(&self, cx: &mut App) -> Result<Value, Option<&'static str>> {
        let text = match &self.control {
            Control::Line(input) => input.read(cx).value().to_string(),
            Control::Text(input) => input.read(cx).value().to_string(),
            Control::Field(editor) => {
                if !editor.update(cx, |editor, cx| editor.check(cx)) {
                    return Err(None);
                }
                return editor.read(cx).value(cx).map_err(|_| None);
            }
            Control::Shares(shares) => return Ok(shares.read(cx).value()),
        };
        match self.row.required && text.trim().is_empty() {
            true => Err(Some(EMPTY)),
            false => Ok(text.into()),
        }
    }

    /// The editor, for a field that has one of its own.
    pub(crate) fn editor(&self) -> Option<&Entity<FieldEditor>> {
        match &self.control {
            Control::Field(editor) => Some(editor),
            _ => None,
        }
    }

    /// What is in a field of its own now, without saying what is wrong with it.
    pub(crate) fn peek(&self, cx: &App) -> Value {
        match &self.control {
            Control::Field(editor) => editor.read(cx).value(cx).unwrap_or_default(),
            _ => Value::Null,
        }
    }

    /// Says what is wrong at each field, and goes to the first of those. Then it gives `None`.
    pub(crate) fn read_all<'a>(
        all: impl IntoIterator<Item = &'a Filled>,
        dialog: &mut WaitingDialog,
        window: &mut Window,
        cx: &mut Context<WaitingDialog>,
    ) -> Option<Values> {
        let mut values = Values::new();
        let mut first = None;
        for it in all {
            match it.value(cx) {
                Ok(value) => drop(values.insert(it.row.name, value)),
                Err(problem) => {
                    if let Some(text) = problem {
                        dialog.set_wrong(it.row.name, Some(text.into()), cx);
                    }
                    first.get_or_insert_with(|| it.focus(cx));
                }
            }
        }
        if let Some(first) = first {
            first.focus(window, cx);
            return None;
        }
        Some(values)
    }

    pub(crate) fn set(&self, value: &Value, window: &mut Window, cx: &mut App) {
        let text = value.as_str().unwrap_or_default().to_string();
        match &self.control {
            Control::Line(input) => {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            Control::Text(input) => {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            Control::Field(editor) => {
                editor.update(cx, |editor, cx| editor.set(value, window, cx));
            }
            Control::Shares(shares) => shares.update(cx, |shares, cx| shares.set(value, cx)),
        }
    }

    /// What is typed goes to Jira as soon as someone presses the button, so nothing changes until
    /// it answers.
    pub(crate) fn draw(&self, dialog: &WaitingDialog, window: &Window, cx: &mut App) -> AnyElement {
        let is_locked = dialog.is_locked();
        if let Control::Shares(shares) = &self.control {
            shares.update(cx, |shares, _| shares.lock(is_locked));
        }
        let problem = dialog.wrong(self.row.name);
        let is_focused = self.focus(cx).is_focused(window);
        let label = self.row.label.clone();
        let id = SharedString::from(self.row.name);
        let input = match &self.control {
            Control::Line(input) => {
                let input = Input::new(input).id(id).aria_label(label.clone());
                let input = input.disabled(is_locked);
                match problem {
                    Some(_) => wrong(input, is_focused, cx).into_any_element(),
                    None => input.into_any_element(),
                }
            }
            control => {
                let control = match control {
                    Control::Text(input) => Textarea::new(input)
                        .aria_label(label.clone())
                        .disabled(is_locked)
                        .into_any_element(),
                    Control::Field(editor) => editor.clone().into_any_element(),
                    Control::Shares(shares) => shares.clone().into_any_element(),
                    Control::Line(_) => return div().into_any_element(),
                };
                match problem {
                    Some(_) => wrong_control(control, is_focused, cx).into_any_element(),
                    None => control,
                }
            }
        };
        // A field editor can't be turned off itself.
        let has_none = matches!(self.control, Control::Field(_) | Control::Shares(_));
        let covers = is_locked && has_none;
        let input = div()
            .relative()
            .child(input)
            .when(covers, |it| it.child(div().absolute().inset_0().occlude()));
        let problem = problem.map(|text| {
            div()
                .id(SharedString::from(format!("wrong-{}", self.row.name)))
                .role(Role::Alert)
                .aria_label(text.clone())
                .test_support()
                .pt_1()
                .text_sm()
                .text_color(cx.roles().danger)
                .child(text)
        });
        let is_choice = matches!(self.row.kind, Kind::Field(FieldKind::Choice(_)));
        let starts_chosen = is_choice && !self.row.value.is_null();
        form::field()
            .label(label)
            // What starts with a choice can't be left empty.
            .required(self.row.required && !starts_chosen)
            .child(v_flex().child(input).children(problem))
            .into_any_element()
    }
}

/// Changes the fields that depend on this one.
fn follow(
    follows: &Follows,
    rows: &[Filled],
    name: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let known = rows.iter().filter_map(|it| {
        let Control::Field(editor) = &it.control else {
            return None;
        };
        Some((it.row.name, editor.read(cx).value(cx).ok()?))
    });
    let values: Values = known.collect();
    for (name, value) in follows(name, &values) {
        let row = rows.iter().find(|it| it.row.name == name);
        if let Some(row) = row.filter(|_| values.get(name) != Some(&value)) {
            row.set(&value, window, cx);
        }
    }
}

/// Shows this field in the dialog, and draws that again when it changes.
pub(crate) fn listen(
    dialog: WaitingDialog,
    it: &Filled,
    cx: &mut Context<WaitingDialog>,
) -> WaitingDialog {
    let name = it.row.name;
    let right = move |dialog: &mut WaitingDialog, cx: &mut Context<WaitingDialog>| {
        dialog.typed(name, cx);
        cx.notify();
    };
    // Lives as long as the input, which the dialog has.
    match &it.control {
        Control::Line(input) => cx.subscribe(input, move |dialog, _, event, cx| {
            if let InputEvent::Change = event {
                right(dialog, cx);
            }
        }),
        Control::Text(input) => cx.subscribe(input, move |dialog, _, event, cx| {
            if let InputEvent::Change = event {
                right(dialog, cx);
            }
        }),
        Control::Field(editor) => cx.subscribe(editor, move |dialog, _, event, cx| {
            if let FieldEvent::Changed = event {
                right(dialog, cx);
            }
        }),
        Control::Shares(shares) => cx.subscribe(shares, move |dialog, _, _: &SharesChanged, cx| {
            right(dialog, cx);
        }),
    }
    .detach();
    dialog.field(name, it.focus(cx))
}

/// What the fields of a form about this space need to know. The space is empty for the whole site.
pub(crate) fn field_place(shell: &Shell, space: &str, cx: &App) -> FieldPlace {
    let key = shell.space(space).and_then(|it| it.json["key"].as_str());
    let space_key = key.unwrap_or_default().to_string();
    let people = shell.people_of(&space_key, cx);
    let store = shell.copy.store.borrow();
    let week_start = store.as_ref().and_then(|it| it.week_start().ok()?);
    drop(store);
    let help = Help {
        questions: shell.editing.questions.clone(),
        people,
        week_start: week_start.unwrap_or(chrono::Weekday::Mon),
        ..Help::default()
    };
    FieldPlace {
        space: space.into(),
        space_key,
        item: None,
        is_subtask: false,
        in_panel: false,
        estimate_of: None,
        help: Rc::new(help),
    }
}

type Make = Rc<dyn Fn(&Values) -> SiteChange>;
type Done = Rc<dyn Fn(&mut Shell, Option<String>, &Values, &mut Window, &mut Context<Shell>)>;

impl Shell {
    /// Opens a form about a space, or about the whole site when that is empty. `make` says what to send, and `done` runs when Jira has it.
    pub(crate) fn ask(
        &mut self,
        space: &str,
        form: Form,
        make: impl Fn(&Values) -> SiteChange + 'static,
        done: impl Fn(&mut Shell, Option<String>, &Values, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<WaitingDialog> {
        self.ask_with(space, form, |_, _| Vec::new(), make, done, window, cx)
    }

    /// The same, for fields that depend on each other.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask_with(
        &mut self,
        space: &str,
        form: Form,
        follows: impl Fn(&'static str, &Values) -> Vec<(&'static str, Value)> + 'static,
        make: impl Fn(&Values) -> SiteChange + 'static,
        done: impl Fn(&mut Shell, Option<String>, &Values, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<WaitingDialog> {
        let follows: Rc<Follows> = Rc::new(follows);
        let place = field_place(self, space, cx);
        let people = place.help.people.clone();
        let rows = form.rows.into_iter();
        let rows: Rc<[Filled]> = rows
            .map(|row| Filled::new(row, &place, window, cx))
            .collect();
        let (drawn, sent, asked, filled) = (rows.clone(), rows.clone(), rows.clone(), rows.clone());
        let about = form.about.map(SharedString::from);
        let content = move |dialog: &WaitingDialog, window: &Window, cx: &mut Context<_>| {
            let about = about.clone().map(|text| {
                div()
                    .id("about")
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .test_support()
                    .text_sm()
                    .child(text)
            });
            let fields: Vec<_> = drawn.iter().map(|it| it.draw(dialog, window, cx)).collect();
            v_flex()
                .gap_4()
                .children(about)
                .when(!fields.is_empty(), |it| {
                    it.child(v_flex().gap_4().children(fields))
                })
                .into_any_element()
        };
        let (make, done): (Make, Done) = (Rc::new(make), Rc::new(done));
        let press = move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<_>| {
            let Some(values) = Filled::read_all(sent.iter(), dialog, window, cx) else {
                return;
            };
            let (change, done) = (make(&values), done.clone());
            let done = move |shell: &mut Shell, id, window: &mut Window, cx: &mut Context<_>| {
                done(shell, id, &values, window, cx);
            };
            dialog.send(change, done, window, cx);
        };
        let shell = cx.weak_entity();
        let is_edit = form.button == "Save";
        let shares = rows.iter().find_map(|it| match &it.row.kind {
            Kind::Shares(sharing) => Some(sharing.known.clone()),
            _ => None,
        });
        let known = people.clone();
        let dialog = cx.new(|cx| {
            let dialog = WaitingDialog::new(shell, form.title, form.button, content, press, cx);
            let dialog = rows
                .iter()
                .fold(dialog, |dialog, it| listen(dialog, it, cx));
            for it in rows.iter() {
                let Control::Field(editor) = &it.control else {
                    continue;
                };
                let (follows, rows, name) = (follows.clone(), rows.clone(), it.row.name);
                cx.subscribe_in(editor, window, move |_, _, event, window, cx| {
                    if let FieldEvent::Changed = event {
                        follow(&*follows, &rows, name, window, cx);
                    }
                })
                .detach();
            }
            let dialog = dialog
                .knows(people)
                .changed_when(move |cx| asked.iter().any(|it| it.is_changed(cx)));
            let dialog = match shares {
                Some(known) => dialog.knows_shares(move |share| Known::name(&known, share)),
                None => dialog,
            };
            let dialog = match form.is_danger {
                true => dialog.danger(),
                false => dialog,
            };
            if !is_edit {
                return dialog;
            }
            dialog.fill(move |theirs, window, cx| {
                for it in filled.iter() {
                    let Some(value) = theirs.get(it.row.own) else {
                        continue;
                    };
                    if let Kind::Field(FieldKind::Choice(all)) = &it.row.kind {
                        let theirs = all.iter().find(|it| *value == *it.id);
                        let theirs = theirs.map(|it| json!({"id": &*it.id, "name": &*it.name}));
                        it.set(&theirs.unwrap_or_default(), window, cx);
                        continue;
                    }
                    // Jira gives only the id of the driver of a version.
                    let id = value["id"].as_str();
                    let person = id.map(|id| match known.iter().find(|it| it.id == id) {
                        Some(person) => person.json(),
                        None => {
                            let name = value["name"].as_str().filter(|name| !name.is_empty());
                            json!({"accountId": id, "displayName": name.unwrap_or(super::SOMEONE)})
                        }
                    });
                    it.set(&person.unwrap_or_else(|| value.clone()), window, cx);
                    follow(&*follows, &filled, it.row.name, window, cx);
                }
            })
        });
        WaitingDialog::open(&dialog, window, cx);
        dialog
    }

    /// The person who is signed in, and everyone with work in this space.
    pub(crate) fn people_of(&self, space_key: &str, cx: &App) -> Vec<Person> {
        let me = self.me();
        let others = self.board_area.read(cx).people_in(space_key);
        let others = others.into_iter().filter(|it| it.id != me.id);
        std::iter::once(me.clone()).chain(others).collect()
    }
}
