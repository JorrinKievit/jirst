//! Changing the fields that several work items share.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    Role, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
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
    edits::{Step, is_new, shared_fields},
    forms::{Form, Purpose},
    model::WorkItem,
};
use serde_json::Value;

use super::{super::ask, super::comment::question, super::why, buttons, show_dialog, work_items};
use crate::{
    fields::{
        FieldEditor, FieldEvent, FieldPlace, FormOf, Help, How, Known, can_edit, takes_more,
        value_of,
    },
    shell::Shell,
    theme::ActiveRoles,
    ui::problem,
};

const KEEP: &str = "Keep as it is";

/// The space and work type of a form.
type About = (String, String);

struct Row {
    field: FormField,
    /// `None` keeps what each of them has.
    how: Option<How>,
    /// While there is something to fill in.
    editor: Option<Entity<FieldEditor>>,
    button: FocusHandle,
    _typing: Option<Subscription>,
}

enum State {
    Asking,
    Failed(SharedString),
    Ready,
}

pub(super) struct FieldsDialog {
    shell: WeakEntity<Shell>,
    items: Vec<u64>,
    /// One work item for each form that they have.
    forms: HashMap<About, (u64, Option<Form>)>,
    state: State,
    place: Option<FieldPlace>,
    rows: Vec<Row>,
    /// The id of the field that the keyboard starts at.
    start: Option<&'static str>,
    scroll: ScrollHandle,
    problem: Option<SharedString>,
    _asking: Task<()>,
}

/// What someone can do with a field, and what that is called.
fn choices(field: &FormField) -> Vec<(&'static str, Option<How>)> {
    let mut all = vec![(KEEP, None)];
    match takes_more(&field.kind) {
        true => all.extend([
            ("Add", Some(How::Add)),
            ("Remove", Some(How::Remove)),
            ("Replace with", Some(How::Set)),
        ]),
        false => all.push(("Change to", Some(How::Set))),
    }
    // A work item always has a type.
    if !field.required && !matches!(field.kind, FieldKind::WorkType(_)) {
        all.push(("Clear", Some(How::Clear)));
    }
    all
}

/// The name of a field in the middle of a sentence. "QA owner" stays as it is.
fn in_sentence(name: &str) -> String {
    let mut letters = name.chars();
    match (letters.next(), letters.next()) {
        (Some(first), Some(second)) if second.is_lowercase() => {
            first.to_lowercase().chain(name.chars().skip(1)).collect()
        }
        _ => name.into(),
    }
}

/// Such as "priority, labels and due date".
fn listed(names: &[String]) -> String {
    match names {
        [all @ .., last] if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        names => names.concat(),
    }
}

impl Shell {
    /// Opens the fields that these work items share.
    pub(crate) fn edit_fields(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_fields_from(None, items, window, cx);
    }

    /// The same, with the keyboard at the labels.
    pub(crate) fn edit_labels_of(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_fields_from(Some("labels"), items, window, cx);
    }

    fn edit_fields_from(
        &mut self,
        start: Option<&'static str>,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.allowed(&items, |may| may.edit, cx);
        if items.is_empty() {
            return;
        }
        let mut forms: HashMap<About, (u64, Option<Form>)> = HashMap::new();
        for item in &items {
            let Some(about) = FormOf::of(item) else {
                continue;
            };
            let about = (about.space, about.work_type);
            let (asked, _) = forms.entry(about).or_insert((item.id, None));
            // Jira can only be asked about one that it has.
            if is_new(*asked) {
                *asked = item.id;
            }
        }
        for ((space, kind), (asked, form)) in &mut forms {
            let purpose = match is_new(*asked) {
                true => Purpose::Create,
                false => Purpose::Edit,
            };
            let store = self.copy.store.borrow();
            *form = store
                .as_ref()
                .and_then(|it| it.form(space, kind, purpose).ok()?);
        }
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let title = format!("Edit {}", work_items(items.len()));
        let shell = cx.weak_entity();
        let ids = items.iter().map(|item| item.id).collect();
        let view = cx.new(|_| FieldsDialog {
            shell,
            items: ids,
            forms,
            state: State::Asking,
            place: None,
            rows: Vec::new(),
            start,
            scroll: ScrollHandle::new(),
            problem: None,
            _asking: Task::ready(()),
        });
        let is_changed =
            |view: &FieldsDialog, _: &App| view.rows.iter().any(|row| row.how.is_some());
        let lose = "Discard what you filled in?";
        show_dialog(
            title,
            lose,
            &view,
            is_changed,
            FieldsDialog::send,
            window,
            cx,
        );
        // It reads this shell.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.ask(window, cx));
        });
    }
}

impl FieldsDialog {
    /// Gets the forms that aren't here yet.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let missing = self.forms.iter().filter(|(_, (_, form))| form.is_none());
        let missing: Vec<(About, u64)> = missing
            .map(|(about, (item, _))| (about.clone(), *item))
            .collect();
        if missing.is_empty() {
            return self.show(window, cx);
        }
        self.state = State::Asking;
        cx.notify();
        let shell = self.shell.upgrade();
        let questions = shell.and_then(|shell| shell.read(cx).editing.questions.clone());
        let asking = ask(
            questions,
            move |jira| {
                let forms = missing.into_iter().map(|(about, item)| {
                    let form = Form {
                        fields: jira.edit_form(item)?,
                        statuses: Vec::new(),
                        at: chrono::Utc::now(),
                    };
                    Ok((about, form))
                });
                forms.collect::<Result<Vec<_>, ApiError>>()
            },
            cx,
        );
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(forms) => {
                    for (about, form) in forms {
                        if let Some((_, known)) = this.forms.get_mut(&about) {
                            *known = Some(form);
                        }
                    }
                    this.show(window, cx);
                }
                Err(error) => {
                    let text = match error {
                        ApiError::Offline => {
                            "Jirst doesn't know yet what you can change on these work items, and \
                             there's no connection"
                                .into()
                        }
                        error => why(&error),
                    };
                    this.state = State::Failed(text.into());
                    cx.notify();
                }
            });
        });
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        let items = shell.items(&self.items, cx);
        let abouts = items.iter().filter_map(FormOf::of);
        let abouts: Vec<FormOf> = abouts.collect();
        let first = items.first().zip(abouts.first());
        let Some((item, about)) = first else {
            self.state = State::Failed("Jirst can't read these work items".into());
            return cx.notify();
        };
        let area = shell.board_area.read(cx);
        let is_subtask = abouts.iter().any(|it| it.is_subtask(area));
        let known = Known {
            copy: &shell.copy,
            board_area: &shell.board_area,
            me: shell.me(),
            questions: shell.editing.questions.clone(),
        };
        self.place = Some(FieldPlace {
            help: Rc::new(Help::read(known, about, Rc::default(), cx)),
            is_subtask,
            space: about.space.clone(),
            space_key: about.space_key.clone(),
            item: Some(item.key.clone()),
            in_panel: false,
            estimate_of: None,
        });
        let forms = self.forms.values().filter_map(|(_, form)| form.as_ref());
        let forms: Vec<&Form> = forms.collect();
        let mut fields = shared_fields(&forms);
        let flag = area.names().and_then(|names| names.flag_field());
        // The flag has an action of its own.
        fields.retain(|field| can_edit(&field.kind, is_subtask) && Some(&*field.id) != flag);
        // Every team-managed space has roles of its own.
        if abouts.iter().any(|it| it.space != about.space) {
            fields.retain(|field| field.kind != FieldKind::Restriction);
        }
        // Here they are only required when someone changes them.
        fields.sort_by_cached_key(|field| field.name.to_lowercase());
        self.rows = fields
            .into_iter()
            .map(|field| Row {
                field,
                how: None,
                editor: None,
                button: cx.focus_handle(),
                _typing: None,
            })
            .collect();
        self.state = State::Ready;
        let start = self
            .rows
            .iter()
            .position(|row| Some(&*row.field.id) == self.start);
        if let Some(row) = self.rows.get(start.unwrap_or_default()) {
            row.button.focus(window, cx);
            self.scroll.scroll_to_item(start.unwrap_or_default());
        }
        cx.notify();
    }

    fn choose(&mut self, at: usize, how: Option<How>, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        let Some((row, place)) = self.rows.get_mut(at).zip(self.place.clone()) else {
            return;
        };
        row.how = how;
        cx.notify();
        if matches!(how, None | Some(How::Clear)) {
            (row.editor, row._typing) = (None, None);
            return row.button.focus(window, cx);
        }
        // What someone filled in stays when they go from "Add" to "Replace with".
        if row.editor.is_none() {
            let field = FormField {
                // Empty would clear it on all of them, and that has a choice of its own.
                required: true,
                ..row.field.clone()
            };
            let editor = cx.new(|cx| FieldEditor::new(&field, &Value::Null, place, window, cx));
            let typing =
                cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                    FieldEvent::Save(_) => this.send(window, cx),
                    FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                    FieldEvent::Changed => {
                        this.problem = None;
                        cx.notify();
                    }
                });
            (row.editor, row._typing) = (Some(editor), Some(typing));
        }
        if let Some(editor) = &row.editor {
            let editor = editor.clone();
            // After the menu gave the keyboard back.
            window.defer(cx, move |window, cx| {
                editor.update(cx, |editor, cx| editor.open(window, cx));
            });
        }
    }

    /// Such as "Change priority and labels of 12 work items".
    fn summary(&self) -> String {
        let changed = self.rows.iter().filter(|row| row.how.is_some());
        let names: Vec<String> = changed.map(|row| in_sentence(&row.field.name)).collect();
        let items = work_items(self.items.len());
        match names.is_empty() {
            true => format!("Nothing changes yet on {items}"),
            false => format!("Change {} of {items}", listed(&names)),
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place.clone() else {
            return;
        };
        let mut wrong = None;
        let mut changes = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            let Some(how) = row.how else { continue };
            let Some(editor) = &row.editor else {
                changes.push((row.field.clone(), how, Value::Null));
                continue;
            };
            let is_right = editor.update(cx, |editor, cx| {
                // A label that someone typed and didn't end counts too.
                editor.end(cx).is_ok() && editor.check(cx)
            });
            match editor.read(cx).value(cx) {
                Ok(value) if is_right => changes.push((row.field.clone(), how, value)),
                _ => wrong = wrong.or(Some((at, editor.focus_handle(cx)))),
            }
        }
        if let Some((at, wrong)) = wrong {
            // It can be scrolled away, and then nobody sees why nothing is saved.
            self.scroll.scroll_to_item(at);
            cx.notify();
            return wrong.focus(window, cx);
        }
        if changes.is_empty() {
            return;
        }
        let found = self.shell.update(cx, |shell, cx| {
            // As they are now, and not when this was opened.
            let items = shell.items(&self.items, cx);
            let area = shell.board_area.read(cx);
            let step = |item: &WorkItem, (field, how, value): &(FormField, How, Value)| {
                let from = value_of(item, field, area.names());
                Some(Step {
                    item: item.id,
                    change: place.change_how(field, *how, from, value)?,
                    after: Vec::new(),
                })
            };
            let steps = items
                .iter()
                .flat_map(|item| changes.iter().filter_map(move |change| step(item, change)));
            let steps: Vec<Step> = steps.collect();
            (shell.asks_about_agents(&steps, cx), steps)
        });
        match found {
            Ok((None, steps)) => self.save(steps, window, cx),
            Ok((Some(title), steps)) => {
                let view = cx.weak_entity();
                let act = move |window: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |this, cx| this.save(steps.clone(), window, cx));
                };
                let buttons = ("Save", "Cancel", ButtonVariant::Primary);
                question(title, buttons, act, window, cx);
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    fn save(&mut self, steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self
            .shell
            .update(cx, |shell, cx| shell.save_steps(steps, cx));
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => {
                self.problem = Some(format!("This isn't saved. {reason}").into());
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    fn row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let choices = choices(&row.field);
        let now = choices.iter().find(|(_, how)| *how == row.how);
        let text = now.map_or(KEEP, |(text, _)| text);
        let view = cx.weak_entity();
        let how = row.how;
        let name = SharedString::from(row.field.name.clone());
        let button = Button::new(SharedString::from(format!("how-{}", row.field.id)))
            .w(px(152.))
            .flex_shrink_0()
            .track_focus(&row.button)
            .accessibility_label(format!("{name}: {text}"))
            .child(div().flex_1().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(menu, |menu, (text, value)| {
                    let (view, value) = (view.clone(), *value);
                    let item = PopupMenuItem::new(*text).checked(value == how);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| view.choose(at, value, window, cx));
                    }))
                })
            });
        let editor = row.editor.clone();
        let editor = editor.map(|editor| div().flex_1().min_w_0().child(editor));
        v_flex()
            .id(SharedString::from(format!("row-{}", row.field.id)))
            .role(Role::Group)
            .aria_label(name.clone())
            .test_support()
            .gap_1()
            // As in the form of a move.
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(button)
                    .children(editor),
            )
            .into_any_element()
    }
}

/// The height of a row with the room below it.
const ROW: f32 = 68.;

impl Render for FieldsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Ends halfway a row, which shows that there are more.
        let rows = window.viewport_size().height * 0.55 / px(ROW);
        let highest = px(ROW) * ((rows - 0.5).floor() + 0.5);
        let body = match &self.state {
            State::Asking => super::super::note("Asking Jira…", cx),
            State::Failed(text) => v_flex()
                .items_start()
                .gap_3()
                .child(problem(text.clone(), cx))
                .child(
                    Button::new("ask-again")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
                )
                .into_any_element(),
            State::Ready if self.rows.is_empty() => super::super::note(
                "These work items have no fields in common that you can change",
                cx,
            ),
            State::Ready => {
                let rows = self.rows.iter().enumerate();
                let rows: Vec<_> = rows.map(|(at, row)| self.row(at, row, cx)).collect();
                let rows = v_flex()
                    .id("fields")
                    .max_h(highest)
                    .gap_3()
                    // Room for the focus rings, which would be cut off.
                    .p_1()
                    .children(rows)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll);
                let rows = div().relative().pt_1().m_neg_1().child(rows);
                rows.vertical_scrollbar(&self.scroll).into_any_element()
            }
        };
        let is_changed = self.rows.iter().any(|row| row.how.is_some());
        let summary = matches!(self.state, State::Ready).then(|| {
            let text = SharedString::from(self.summary());
            div()
                .id("summary")
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .when(!is_changed, |it| it.text_color(cx.roles().text_muted))
                .child(text)
        });
        let send = Button::new("save-fields")
            .label("Save")
            .disabled(!is_changed);
        let send = send.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(body)
            .children(summary)
            .children(self.problem.clone().map(|text| problem(text, cx)))
            .child(buttons(send))
    }
}
