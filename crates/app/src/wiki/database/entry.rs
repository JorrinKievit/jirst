//! One entry: the panel with all its fields, and changing them there or in a cell.

use std::{collections::BTreeMap, rc::Rc, sync::Arc};

use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};
use gpui_kit::{
    AnyElement, Context, Entity, Focusable, IntoElement, Pixels, Point, Role, SharedString,
    Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    ask::FieldKind,
    facts::Named,
    wiki::{
        databases::{CantChange, CellChange, Entry, Field, Kind, Tag, Value, link_in},
        edits::WikiState,
    },
};
use serde_json::{Value as Json, json};

use super::{
    DatabaseView, Panel,
    cell::{To, icon, on_one_line, says},
};
use crate::{
    edit::comment::{DISCARD, confirm},
    fields::{FieldEditor, FieldEvent, FieldPlace, Left},
    theme::ActiveRoles,
    ui,
    wiki::actions::Refusal,
};

/// What someone types a value in.
#[derive(Clone)]
pub enum Editor {
    Line(Entity<InputState>),
    /// In the panel, where there is room for more lines.
    Long(Entity<TextareaState>),
    Field(Entity<FieldEditor>),
}

/// The value that is being changed.
pub struct Editing {
    pub entry: String,
    pub field: Arc<Field>,
    /// What the person saw.
    saw: Value,
    pub in_panel: bool,
    pub editor: Editor,
    /// Someone was asked whether to discard it.
    asks: bool,
    _listening: Subscription,
}

/// The kinds that Confluence takes from elsewhere. It says so in the documentation.
pub fn can_write(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Text | Kind::Number | Kind::Checkbox | Kind::Date | Kind::Tags
    )
}

fn field_kind(field: &Field, now: &Value) -> Option<FieldKind> {
    Some(match field.kind {
        Kind::Number => FieldKind::Number,
        Kind::Date if field.has_time => FieldKind::DateTime,
        Kind::Date => FieldKind::Date,
        Kind::Tags => {
            let mut all = field.options.clone();
            // One that someone took out of the field can still be on an entry.
            if let Value::Tags(tags) = now {
                let gone = tags
                    .iter()
                    .filter(|it| all.iter().all(|has| has.id != it.id));
                let gone: Vec<Tag> = gone.cloned().collect();
                all.extend(gone);
            }
            FieldKind::Choices(all.iter().map(named).collect())
        }
        _ => return None,
    })
}

pub(super) fn named(tag: &Tag) -> Named {
    Named {
        id: tag.id.as_str().into(),
        name: tag.label.as_str().into(),
    }
}

/// As the editors of Jirst want it.
pub(super) fn to_editor(field: &Field, value: &Value) -> Json {
    match value {
        Value::Number { value, .. } => json!(field.shown_number(*value)),
        Value::Day(day) if field.has_time => {
            let start = day.and_time(NaiveTime::MIN);
            let start = Local.from_local_datetime(&start).earliest();
            json!(start.map(|it| it.to_rfc3339()))
        }
        Value::Day(day) => json!(day.to_string()),
        Value::Time(time) if field.has_time => json!(time.to_rfc3339()),
        Value::Time(time) => json!(time.with_timezone(&Local).date_naive().to_string()),
        Value::Tags(tags) => tags
            .iter()
            .map(|it| json!({"id": it.id, "name": it.label}))
            .collect(),
        _ => Json::Null,
    }
}

/// `None` for something that isn't of this field.
pub(super) fn from_editor(field: &Field, json: &Json) -> Option<Value> {
    if json.is_null() {
        return Some(Value::Empty);
    }
    Some(match field.kind {
        Kind::Number => field.typed_number(json.as_f64()?),
        Kind::Date => {
            let text = json.as_str()?;
            match text.parse::<NaiveDate>() {
                Ok(day) => Value::Day(day),
                Err(_) => {
                    let time = DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z");
                    Value::Time(time.or_else(|_| DateTime::parse_from_rfc3339(text)).ok()?)
                }
            }
        }
        Kind::Tags => {
            let tags = json.as_array()?.iter();
            let tags = tags.filter_map(|it| {
                Some(Tag {
                    id: it["id"].as_str()?.into(),
                    label: it["name"].as_str()?.into(),
                })
            });
            match tags.collect::<Vec<_>>() {
                tags if tags.is_empty() => Value::Empty,
                tags => Value::Tags(tags),
            }
        }
        _ => return None,
    })
}

fn text_value(text: &str) -> Value {
    match text.is_empty() {
        true => Value::Empty,
        false => Value::Text {
            plain: text.into(),
            rich: None,
        },
    }
}

impl Editor {
    pub fn draw(
        &self,
        field: &Field,
        in_panel: bool,
        _: &Window,
        _: &mut gpui_kit::App,
    ) -> AnyElement {
        let label = SharedString::from(field.name.clone());
        match self {
            Editor::Line(input) => {
                let input = Input::new(input).id("entry-line").aria_label(label);
                let input = input.when(!in_panel, |it| it.appearance(false).px_1p5());
                input.into_any_element()
            }
            Editor::Long(input) => Textarea::new(input).aria_label(label).into_any_element(),
            Editor::Field(field) => div()
                .w_full()
                .min_w_0()
                .child(field.clone())
                .into_any_element(),
        }
    }
}

impl DatabaseView {
    pub fn open_id(&self) -> Option<&str> {
        match &self.panel {
            Some(Panel::Entry(id)) => Some(id),
            _ => None,
        }
    }

    /// Shows an entry in the panel. The keyboard goes there when someone used it to come here.
    pub fn open_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish(cx) {
            return;
        }
        let id = &*self.id_now(id);
        self.panel = Some(Panel::Entry(id.into()));
        self.cursor = Some(id.into());
        self.show_rows(cx);
        let row = self.row_of(id);
        if let Some(row) = row {
            let column = self.table.read(cx).delegate().chosen.map_or(0, |it| it.1);
            self.go(row, column, cx);
        }
        if window.last_input_was_keyboard() || self.is_narrow() {
            self.panel_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn row_of(&self, id: &str) -> Option<usize> {
        let mut entries = self.data.shown.entries.iter();
        entries.position(|it| it.id == id)
    }

    fn entry_at(&self, row: usize) -> Option<Arc<Entry>> {
        self.data.shown.entries.get(row).cloned()
    }

    /// Why someone can't change this here. `None` when they can.
    pub(super) fn why_not(&self, field: &Field, value: &Value) -> Option<CantChange> {
        if let Err(why) = self.may {
            return Some(why);
        }
        match value {
            _ if !can_write(&field.kind) => Some(CantChange::Field),
            // There is something, and it isn't known what would get lost.
            Value::Hidden | Value::Unknown(_) => Some(CantChange::Field),
            Value::Text {
                rich: Some(rich), ..
            } if jirst_core::wiki::databases::is_formatted(rich) => Some(CantChange::Formatted),
            _ => None,
        }
    }

    /// A click on a cell, or Enter in it. A key always does something or says why not.
    pub(super) fn press_cell(
        &mut self,
        row: usize,
        column: usize,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.entry_at(row) else {
            return;
        };
        self.table.update(cx, |table, _| {
            table.delegate_mut().is_other = false;
        });
        let field = column.checked_sub(1);
        let Some(field) = field.and_then(|it| self.data.shown.fields.get(it)).cloned() else {
            if by_key {
                self.open_entry(&entry.id, window, cx);
            }
            return;
        };
        let value = entry.value(&field.id);
        let Some(why) = self.why_not(&field, value) else {
            return self.edit(&entry.id, &field, false, window, cx);
        };
        if !by_key {
            return;
        }
        match self.data.only_way(value) {
            Some(to) => self.data.ways.clone().go(to, window, cx),
            // The panel has every link in it.
            None if matches!(value, Value::Links(_) | Value::Refs(_)) => {
                self.open_entry(&entry.id, window, cx);
            }
            None => self.say(why.to_string(), cx),
        }
    }

    /// Opens what changes a value, in its place.
    pub(super) fn edit(
        &mut self,
        entry: &str,
        field: &Arc<Field>,
        in_panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = |it: &Editing| it.entry == entry && it.field.id == field.id;
        if self.editing.as_ref().is_some_and(is_open) || !self.finish(cx) {
            return;
        }
        let Some(of) = self.data.entry(entry).cloned() else {
            return;
        };
        let value = of.value(&field.id).clone();
        if let Some(why) = self.why_not(field, &value) {
            return self.say(why.to_string(), cx);
        }
        if let Value::Checked(_) | Value::Empty = value
            && field.kind == Kind::Checkbox
        {
            let to = Value::Checked(value != Value::Checked(true));
            return self.change(entry, field, value, to, cx);
        }
        let text = match &value {
            Value::Text { plain, .. } => plain.clone(),
            _ => String::new(),
        };
        // One line would lose the others.
        if !in_panel && text.contains('\n') {
            let id = entry.to_string();
            self.open_entry(&id, window, cx);
            return self.edit(&id, field, true, window, cx);
        }
        let (editor, listening) = match field_kind(field, &value) {
            Some(kind) => {
                let about = (field.id.clone(), field.name.clone());
                let help = Rc::clone(if in_panel {
                    &self.help
                } else {
                    &self.cell_help
                });
                let place = FieldPlace {
                    space: String::new(),
                    space_key: String::new(),
                    item: None,
                    is_subtask: false,
                    in_panel: true,
                    estimate_of: None,
                    help,
                };
                let form = jirst_core::ask::FormField {
                    // A field with this name of Jira's would look like that one.
                    id: format!("database.{}", about.0),
                    name: about.1,
                    required: false,
                    kind,
                    default: None,
                    operations: Vec::new(),
                };
                let json = to_editor(field, &value);
                let editor = cx.new(|cx| FieldEditor::new(&form, &json, place, window, cx));
                let listening =
                    cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                        FieldEvent::Changed => {}
                        FieldEvent::Cancel => this.leave(None, window, cx),
                        FieldEvent::Save(left) => this.leave(Some(*left), window, cx),
                    });
                (Editor::Field(editor), listening)
            }
            None if in_panel => {
                let input = cx.new(|cx| {
                    let input = TextareaState::new(window, cx).auto_grow(2, 12);
                    input.default_value(text.clone())
                });
                let listening = cx.subscribe_in(&input, window, Self::typed);
                input.update(cx, |it, cx| it.focus(window, cx));
                (Editor::Long(input), listening)
            }
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
                let listening = cx.subscribe_in(&input, window, Self::typed);
                input.update(cx, |it, cx| {
                    it.focus(window, cx);
                    it.select_all(window, cx);
                });
                (Editor::Line(input), listening)
            }
        };
        self.editing = Some(Editing {
            entry: entry.into(),
            field: field.clone(),
            saw: value,
            in_panel,
            editor,
            asks: false,
            _listening: listening,
        });
        self.show_rows(cx);
        cx.notify();
    }

    fn typed<T: 'static>(
        &mut self,
        _: &Entity<T>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { secondary, .. } => {
                let is_line = |it: &Editing| matches!(it.editor, Editor::Line(_));
                if *secondary || self.editing.as_ref().is_some_and(is_line) {
                    self.leave(Some(Left::Here), window, cx);
                }
            }
            // Someone who answers a question about it hasn't left it.
            InputEvent::Blur
                if self.editing.as_ref().is_some_and(|it| it.asks)
                    && window.has_active_dialog(cx) => {}
            InputEvent::Blur => self.leave(Some(Left::Elsewhere), window, cx),
            _ => {}
        }
    }

    /// What is typed, when it is another value. `Err` says what is wrong with it.
    fn typed_value(&self, editing: &Editing, cx: &gpui_kit::App) -> Result<Option<Value>, String> {
        let text = match &editing.editor {
            Editor::Line(input) => input.read(cx).value(),
            Editor::Long(input) => input.read(cx).value(),
            Editor::Field(editor) => {
                let editor = editor.read(cx);
                if !editor.is_changed(cx) {
                    return Ok(None);
                }
                let value = editor.value(cx)?;
                return Ok(from_editor(&editing.field, &value));
            }
        };
        let was = match &editing.saw {
            Value::Text { plain, .. } => plain,
            _ => "",
        };
        Ok((*text != *was).then(|| text_value(&text)))
    }

    /// The keyboard leaves the editor. `None` when someone doesn't want what they typed.
    fn leave(&mut self, saves: Option<Left>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let had_keyboard = match &editing.editor {
            Editor::Line(it) => it.focus_handle(cx).contains_focused(window, cx),
            Editor::Long(it) => it.focus_handle(cx).contains_focused(window, cx),
            Editor::Field(it) => it.focus_handle(cx).contains_focused(window, cx),
        };
        let in_panel = editing.in_panel;
        if saves.is_some() {
            self.save(&editing, cx);
        }
        self.show_rows(cx);
        if saves != Some(Left::Elsewhere) || had_keyboard {
            match in_panel {
                true => self.panel_focus.focus(window, cx),
                false => self.focus(cx).focus(window, cx),
            }
        }
        let chosen = self.table.read(cx).delegate().chosen;
        if let (false, Some((row, column))) = (in_panel, chosen) {
            match saves {
                Some(Left::Next) if column < self.data.shown.fields.len() => {
                    self.go(row, column + 1, cx);
                }
                Some(Left::Previous) if column > 1 => self.go(row, column - 1, cx),
                _ => {}
            }
        }
        cx.notify();
    }

    fn save(&mut self, editing: &Editing, cx: &mut Context<Self>) {
        match self.typed_value(editing, cx) {
            Ok(Some(to)) => {
                let field = editing.field.clone();
                self.change(&editing.entry, &field, editing.saw.clone(), to, cx);
            }
            Ok(None) => {}
            Err(wrong) => self.say(not_saved(&wrong), cx),
        }
    }

    /// Someone goes on without leaving the editor first. `false` when something is wrong in it, and
    /// then it stays.
    pub(super) fn finish(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editing) = &self.editing else {
            return true;
        };
        if let Editor::Field(editor) = &editing.editor
            && editor
                .clone()
                .update(cx, |it, cx| it.end(cx).is_err() && !it.check(cx))
        {
            return false;
        }
        if let Some(editing) = self.editing.take() {
            self.save(&editing, cx);
        }
        self.show_rows(cx);
        true
    }

    /// What someone was still typing when Jirst closes.
    pub fn take_change(&mut self, cx: &gpui_kit::App) -> Option<(u64, CellChange)> {
        let editing = self.editing.take()?;
        let to = self.typed_value(&editing, cx).ok()??;
        let change = CellChange {
            entry: editing.entry,
            field: editing.field.id.clone(),
            saw: editing.saw,
            to,
        };
        Some((self.id, change))
    }

    /// What is wrong with what someone was typing, so it can't be saved.
    pub(super) fn wrong(&self, cx: &gpui_kit::App) -> Option<String> {
        self.typed_value(self.editing.as_ref()?, cx).err()
    }

    pub(super) fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        let is_changed = self.editing.as_ref();
        let is_changed = is_changed.and_then(|it| self.typed_value(it, cx).ok().flatten());
        let is_changed = is_changed.is_some();
        let Some(editing) = &mut self.editing else {
            if self.panel_focus.contains_focused(window, cx) {
                self.close_panel(window, cx);
                return cx.stop_propagation();
            }
            return cx.propagate();
        };
        cx.stop_propagation();
        if !matches!(editing.editor, Editor::Long(_)) || !is_changed {
            return self.leave(None, window, cx);
        }
        editing.asks = true;
        let this = cx.weak_entity();
        let title = format!("Discard your change of {}?", editing.field.name);
        let act = move |window: &mut Window, cx: &mut gpui_kit::App| {
            let _ = this.update(cx, |this, cx| this.leave(None, window, cx));
        };
        confirm(title, DISCARD, act, window, cx);
    }

    /// Gives a cell another value. It shows at once, and Confluence hears it later.
    pub(super) fn change(
        &mut self,
        entry: &str,
        field: &Field,
        saw: Value,
        to: Value,
        cx: &mut Context<Self>,
    ) {
        let entry = self.id_now(entry);
        self.put_value(&entry, &field.id, to.clone(), cx);
        let change = CellChange {
            entry,
            field: field.id.clone(),
            saw,
            to,
        };
        let id = self.id;
        self.write(
            move |store, now| {
                let done = store.change_entries(id, &[change], now);
                said(done)
            },
            |_, (), _| {},
            cx,
        );
    }

    /// Adds an entry, and opens it when it is there.
    pub fn add_entry(&mut self, values: BTreeMap<String, Value>, cx: &mut Context<Self>) {
        if let Err(why) = self.may {
            return self.say(why.to_string(), cx);
        }
        if !self.finish(cx) {
            return;
        }
        let id = self.id;
        self.write(
            move |store, now| said(store.add_entries(id, &[values], now)),
            |this, ids, cx| {
                this.opens_soon = ids.into_iter().next();
                cx.notify();
            },
            cx,
        );
    }

    fn duplicate(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.data.entry(&self.id_now(id)).cloned() else {
            return;
        };
        let (mut values, mut left) = (BTreeMap::new(), Vec::new());
        for field in &self.data.database.fields {
            let value = entry.value(&field.id);
            match self.why_not(field, value) {
                None if *value != Value::Empty => {
                    values.insert(field.id.clone(), value.clone());
                }
                Some(_) if *value != Value::Empty && *value != Value::Hidden => {
                    left.push(field.name.clone());
                }
                _ => {}
            }
        }
        if !left.is_empty() && self.may.is_ok() {
            let left = left.join(", ");
            self.say(
                format!("Only Confluence itself can copy this, so it stays empty: {left}"),
                cx,
            );
        }
        self.add_entry(values, cx);
    }

    /// The menu with everything about an entry. `field` is the one that the menu is on.
    pub(super) fn entry_items(
        &self,
        entry: &Entry,
        field: Option<Arc<Field>>,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let this = cx.weak_entity();
        let id: Rc<str> = entry.id.as_str().into();
        // Confluence doesn't have a new one yet, so there is no link to it.
        let link = self.url.as_ref().filter(|_| !is_new(&entry.id));
        let link = link.map(|url| link_in(url, Some(&entry.id), None).to_string());
        let value = field.map(|it| self.data.words(&it, entry));
        let may_add = self.may.is_ok();
        let moves = self.moves_of(entry);
        move |menu, window, cx| {
            type Act = fn(&mut DatabaseView, &str, &mut Window, &mut Context<DatabaseView>);
            let line = |label: &'static str, act: Act| {
                let (this, id) = (this.clone(), id.clone());
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let (this, id) = (this.clone(), id.clone());
                    // The menu gives the keyboard back after this.
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |this, cx| act(this, &id, window, cx));
                    });
                })
            };
            let copy = |label: &'static str, text: Option<String>, said: &'static str| {
                let this = this.clone();
                PopupMenuItem::new(label)
                    .disabled(text.is_none())
                    .on_click(move |_, _, cx| {
                        let Some(text) = text.clone() else { return };
                        let _ = this.update(cx, |this, cx| this.copy_text(text, said, cx));
                    })
            };
            let menu = menu
                .item(line("Open", |it, id, window, cx| {
                    it.open_entry(id, window, cx)
                }))
                .item(copy("Copy link", link.clone(), "Copied the link"));
            let menu = match value.clone().filter(|it| !it.is_empty()) {
                Some(value) => menu.item(copy("Copy value", Some(value), "Copied the value")),
                None => menu,
            };
            let menu = match may_add {
                true => menu.item(line("Duplicate", |it, id, _, cx| it.duplicate(id, cx))),
                false => menu,
            };
            let menu = match moves.is_empty() {
                true => menu,
                false => {
                    let (this, id, moves) = (this.clone(), id.clone(), moves.clone());
                    menu.submenu("Move to", window, cx, move |menu, _, _| {
                        moves.iter().fold(menu, |menu, (label, from, to)| {
                            let (this, id) = (this.clone(), id.clone());
                            let (from, to) = (from.clone(), to.clone());
                            let item = PopupMenuItem::new(label.clone());
                            menu.item(item.on_click(move |_, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.move_card(&id, from.as_deref(), to.as_ref(), cx);
                                });
                            }))
                        })
                    })
                }
            };
            let delete = {
                let link = link.clone();
                PopupMenuItem::new("Delete in the browser…")
                    .disabled(link.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(link) = &link {
                            cx.open_url(link);
                        }
                    })
            };
            menu.separator().item(delete)
        }
    }

    pub(super) fn open_menu_of(
        &mut self,
        row: usize,
        column: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.entry_at(row) else {
            return;
        };
        let field = column.checked_sub(1);
        let field = field.and_then(|it| self.data.shown.fields.get(it)).cloned();
        self.menu_of_entry(&entry, field, at, window, cx);
    }

    pub(super) fn menu_of_entry(
        &mut self,
        entry: &Entry,
        field: Option<Arc<Field>>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("Actions for {}", self.data.title(entry));
        let items = self.entry_items(entry, field, cx);
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            items(menu.accessibility_label(label), window, cx)
        });
        self.menu_at(at, menu, window, cx);
    }

    // How the panel looks.

    pub(super) fn entry_panel(
        &self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.data.entry(id).cloned() else {
            let gone = match self.loading.is_some() || self.writing > 0 {
                true => "Getting this entry…",
                false => "This entry isn't in the database any more.",
            };
            return div()
                .p_4()
                .child(says("entry-gone", gone, cx))
                .into_any_element();
        };
        let title = self.data.title(&entry);
        let actions = self.entry_items(&entry, None, cx);
        let menu = Button::new("entry-actions")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Actions for {title}"))
            .dropdown_menu(actions);
        let top = self.panel_top("entry-title", title, Some(menu.into_any_element()), cx);
        let is_hidden = self.row_of(id).is_none();
        let hidden = is_hidden.then(|| {
            let text = "This view doesn't show this entry, because of its filters or the search.";
            says("entry-not-in-view", text, cx)
        });
        let fields = self.data.database.fields.clone();
        let rows: Vec<_> = fields
            .iter()
            .map(|field| self.field_row(&entry, field, window, cx))
            .collect();
        v_flex()
            .size_full()
            .min_h_0()
            .child(top)
            .child(
                v_flex()
                    .id("entry-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_6()
                    .gap_3()
                    .children(hidden)
                    .children(rows),
            )
            .into_any_element()
    }

    fn field_row(
        &self,
        entry: &Entry,
        field: &Arc<Field>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let value = entry.value(&field.id);
        let why = self.why_not(field, value);
        let is_here =
            |it: &&Editing| it.in_panel && it.entry == entry.id && it.field.id == field.id;
        let words = self.data.words(field, entry);
        let said = match words.is_empty() {
            true => format!("{}: Empty", field.name),
            false => format!("{}: {words}", field.name),
        };
        let shown = match self.editing.as_ref().filter(is_here) {
            Some(editing) => {
                let editor = editing.editor.clone();
                let hint = matches!(editor, Editor::Long(_)).then(|| {
                    let text = "Ctrl+Enter saves, Escape leaves it as it was.";
                    says("long-hint", text, cx)
                });
                v_flex()
                    .gap_1()
                    .child(editor.draw(field, true, window, cx))
                    .children(hint)
                    .into_any_element()
            }
            None => {
                let id = format!("panel-{}", field.id);
                let drawn = match value {
                    // With all its lines.
                    Value::Text { plain, .. } if !plain.is_empty() => {
                        div().min_w_0().child(plain.clone()).into_any_element()
                    }
                    Value::Empty => {
                        let empty = if why.is_none() {
                            "Add a value"
                        } else {
                            "Empty"
                        };
                        let empty = div().text_color(roles.text_muted).child(empty);
                        empty.into_any_element()
                    }
                    // One below the other, because there can be many.
                    Value::Links(_) | Value::Refs(_) => self.each_way(&id, field, value, cx),
                    _ => self.data.draw(&id, field, entry, cx),
                };
                let (of, editing) = (entry.id.clone(), field.clone());
                let row = h_flex()
                    .id(SharedString::from(id))
                    .min_h_7()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .child(drawn);
                match why {
                    Some(why) => {
                        // Only of the field itself: that nothing can be changed is said once.
                        let is_own = self.may.is_ok() && *value != Value::Hidden;
                        let note = is_own.then(|| says("field-why", why.to_string(), cx));
                        let row = row
                            .role(Role::Label)
                            .aria_label(said)
                            .test_support()
                            .when(is_own, |it| it.text_color(roles.text_muted));
                        v_flex().child(row).children(note).into_any_element()
                    }
                    None => {
                        let button = Button::new(SharedString::from(format!("edit-{}", field.id)))
                            .ghost()
                            .w_full()
                            .h_auto()
                            .px_2()
                            .justify_start()
                            .accessibility_label(format!("Change {said}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit(&of, &editing, true, window, cx);
                            }))
                            .child(row);
                        div().mx(gpui_kit::px(-8.)).child(button).into_any_element()
                    }
                }
            }
        };
        let head = h_flex()
            .gap_1()
            .text_xs()
            .text_color(roles.text_muted)
            .child(Icon::new(icon(&field.kind)).xsmall())
            .child(ui::name("entry-field", field.name.clone()));
        v_flex()
            .id(SharedString::from(format!("field-{}", field.id)))
            .flex_shrink_0()
            .gap_0p5()
            .child(head)
            .child(shown)
            .children(self.conflict_of(&entry.id, field, cx))
            .into_any_element()
    }

    fn each_way(
        &self,
        id: &str,
        field: &Field,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let each: Vec<Value> = match value {
            Value::Links(all) => all
                .iter()
                .map(|it| Value::Links(vec![it.clone()]))
                .collect(),
            Value::Refs(all) => all.iter().map(|it| Value::Refs(vec![it.clone()])).collect(),
            _ => Vec::new(),
        };
        let each = each.into_iter().enumerate().map(|(at, one)| {
            let of = Entry {
                id: String::new(),
                values: BTreeMap::from([(field.id.clone(), one.clone())]),
            };
            let drawn = self.data.draw(&format!("{id}-{at}"), field, &of, cx);
            let open = self.data.only_way(&one).map(|to| {
                let ways = self.data.ways.clone();
                let text = on_one_line(&self.data.words(field, &of));
                Button::new(SharedString::from(format!("open-{id}-{at}")))
                    .ghost()
                    .xsmall()
                    .icon(match to {
                        To::Address(_) => IconName::ExternalLink,
                        _ => IconName::ChevronRight,
                    })
                    .accessibility_label(format!("Open {text}"))
                    .on_click(move |_, window, cx| ways.go(to.clone(), window, cx))
            });
            let line = h_flex().min_w_0().max_w_full().gap_1();
            line.child(drawn).children(open)
        });
        v_flex()
            .min_w_0()
            .children(each.collect::<Vec<_>>())
            .into_any_element()
    }

    /// Someone else changed it too, or Confluence didn't take it.
    fn conflict_of(
        &self,
        entry: &str,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut edits = self.edits.iter();
        let edit = edits.find(|it| {
            it.entry == entry && it.field.as_ref() == Some(&field.id) && super::needs_you(&it.state)
        })?;
        let words = |value: &Option<Value>| {
            let value = value.as_ref().filter(|it| **it != Value::Empty);
            let words =
                value.map(|it| super::cell::words(&self.data.database, field, it, self.data.zone));
            words.unwrap_or_else(|| "nothing".into())
        };
        let mine = words(&edit.mine);
        let text = match &edit.state {
            WikiState::Conflict => format!(
                "You made this {mine}. Meanwhile someone else made it {}.",
                words(&edit.theirs)
            ),
            WikiState::Refused(why) => format!("You made this {mine}, and it didn't arrive: {why}"),
            _ => format!("You made this {mine}. Confluence didn't say whether it got that."),
        };
        Some(self.answer(edit, text, cx))
    }
}

pub(super) fn not_saved(wrong: &str) -> String {
    format!("What you changed isn't saved. {wrong}")
}

/// The id of an entry that is only here.
pub(super) fn is_new(id: &str) -> bool {
    id.starts_with("new:")
}

/// What the store says, for who changed something.
pub(super) fn said<T>(
    done: Result<Result<T, CantChange>, jirst_core::store::StoreError>,
) -> Result<T, Refusal> {
    match done {
        Ok(done) => done.map_err(|why| Refusal::Said(why.to_string())),
        Err(_) => Err(Refusal::Said("Jirst couldn't save that now".into())),
    }
}
