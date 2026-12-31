//! Changing a field in its place in the panel, and what Jira lets someone change.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyContext, Pixels, SharedString,
    Subscription, Task, Window, prelude::*, px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    edits::{Change, is_new},
    forms::Purpose,
    item_layout::ItemLayout,
    model::{RefKind, Reference, WorkItem},
    store::Store,
};
use serde_json::Value;

use super::{
    Content, Panel, REST,
    fields::{Field, How},
    pictures::can_pass,
    project_above,
};
use crate::{
    edit::{comment::DESCRIPTION, why},
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, Left, can_edit, value_of},
    message::Notification,
};

/// How long a form is used before Jira is asked again.
const KEEP: TimeDelta = TimeDelta::hours(1);
pub(super) const OFFLINE: &str = "Jirst needs a connection once to know what you can change here";

/// What someone can fill in, for all work items of one space and work type.
#[derive(Clone)]
pub(super) struct Form {
    pub fields: Rc<[FormField]>,
    pub at: DateTime<Utc>,
}

/// The forms that Jira gave since the start, by space and work type. Sync stores them a moment
/// later.
pub(super) type Forms = HashMap<(String, String), Form>;

/// What Jira said about layouts since the start, by the setting that keeps them.
pub(super) type Layouts = HashMap<String, Layout>;

/// Which fields Jira shows on a work item.
#[derive(Clone, Default)]
pub(super) struct Layout {
    /// The setting that keeps it. `None` when Jira left out what the work item is.
    setting: Option<String>,
    /// `None` when nobody knows. Then Jirst has an order of its own.
    pub fields: Option<Rc<ItemLayout>>,
    /// When Jira answered, also when it wouldn't say.
    at: Option<DateTime<Utc>>,
}

impl Layout {
    pub fn of(store: &Store, heard: &Layouts, item: &WorkItem, site: &[Reference]) -> Layout {
        let Some(setting) = ItemLayout::setting(item, site) else {
            return Layout::default();
        };
        if let Some(heard) = heard.get(&setting) {
            return heard.clone();
        }
        let stored = store.setting(&setting).ok().flatten();
        let stored = stored.and_then(|json| serde_json::from_str(&json).ok());
        let (at, fields): (Option<DateTime<Utc>>, Option<ItemLayout>) = stored.unzip();
        Layout {
            setting: Some(setting),
            fields: fields.map(Rc::new),
            at,
        }
    }
}

/// The field that is being changed.
pub(super) struct InPlace {
    pub field: String,
    pub editor: Entity<FieldEditor>,
    /// As high as the value was, so nothing below it moves.
    pub height: Pixels,
    _listening: Subscription,
}

/// What the open work item remembers about its fields.
#[derive(Default)]
pub(super) struct Fields {
    pub in_place: Option<InPlace>,
    /// Asked for with a key, before the form was here.
    wanted: Option<&'static str>,
    /// Why nobody knows what can be changed.
    pub no_form: Option<SharedString>,
    has_asked: bool,
    has_asked_layout: bool,
    /// The buttons that open them, for the keyboard. What can't be changed has one for its menu.
    pub buttons: HashMap<String, FocusHandle>,
    pub heights: HashMap<String, Rc<Cell<Pixels>>>,
    /// Where each row was drawn.
    pub rows: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Fields that were empty, and stay below "Show more fields" while that is open.
    pub below: HashSet<String>,
    /// The fields that have a place already.
    placed: HashSet<String>,
    /// The estimate, asked for because the copy has none.
    pub estimate: Option<Option<f64>>,
    asking_estimate: Option<Task<()>>,
    /// The field that has to come into view when it is drawn.
    pub reveal: Rc<Cell<bool>>,
}

impl Fields {
    pub fn button(&mut self, field: &str, cx: &App) {
        if !self.buttons.contains_key(field) {
            let button = cx.focus_handle().tab_stop(true);
            self.buttons.insert(field.into(), button);
            self.heights.insert(field.into(), Rc::default());
        }
    }

    /// A field keeps the place that it had first, so nothing jumps when someone fills it in or
    /// empties it. While the empty ones are folded away, one with a value has to show.
    pub fn place(&mut self, field: &str, is_empty: bool, is_unfolded: bool) {
        if self.placed.insert(field.into()) {
            if is_empty {
                self.below.insert(field.into());
            }
        } else if !is_empty && !is_unfolded {
            self.below.remove(field);
        }
    }
}

impl Fields {
    /// Whether it is behind "Show more fields". A pinned one never is.
    pub(super) fn is_below(&self, field: &Field) -> bool {
        !field.is_pinned && self.below.contains(&field.id)
    }
}

impl Content {
    /// The field that says who can see the work item.
    pub(super) fn lock(&self) -> Option<&Field> {
        self.fields.iter().find(|field| field.is_lock())
    }
}

/// Whether the keyboard is in a text, wherever that is.
pub(super) fn is_typing(window: &Window) -> bool {
    let is_text = |it: &KeyContext| it.contains("Input") || it.contains("RichText");
    window.context_stack().iter().any(is_text)
}

/// What there is to change a field with in a row of another screen.
pub enum InRow {
    Editor(Entity<FieldEditor>),
    /// This person can't change it.
    Not,
    /// Jira has to say first. Give the answer to [`Panel::know_form`].
    Unknown(FormOf),
}

impl Panel {
    /// The editor of a field of a work item that doesn't have to be open here. The panel has the
    /// forms, so this works without one too.
    pub(crate) fn in_row(
        &mut self,
        item: u64,
        field: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> InRow {
        let found = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|store| {
                let item = store.work_item(&store.key_of(item).ok()??).ok()??;
                let form = self.form_of(store, &item);
                let space = item.fields["project"]["id"].as_str().unwrap_or_default();
                let may = store.may(space).ok().flatten();
                Some((item, form, may.is_none_or(|may| may.edit)))
            })
        };
        let Some((item, form, may_edit)) = found else {
            return InRow::Not;
        };
        if !may_edit {
            return InRow::Not;
        }
        let estimate = self.board_area.read(cx).estimate_of(item.id);
        let estimate = estimate.filter(|(_, id)| id == field);
        let Some(form) = form else {
            return FormOf::of(&item).map_or(InRow::Not, InRow::Unknown);
        };
        let known = form.fields.iter().find(|it| it.id == field).cloned();
        // Jira takes the estimate of a board, also when the form doesn't have it.
        let known = known.or_else(|| {
            let name = self
                .board_area
                .read(cx)
                .names()?
                .field_name(field)
                .to_string();
            estimate.as_ref().map(|_| FormField {
                id: field.into(),
                name,
                required: false,
                kind: match field.starts_with("time") {
                    true => FieldKind::Time,
                    false => FieldKind::Number,
                },
                default: None,
                operations: vec!["set".into()],
            })
        });
        let is_subtask =
            FormOf::of(&item).is_some_and(|it| it.is_subtask(self.board_area.read(cx)));
        let known = known.filter(|it| can_edit(&it.kind, is_subtask));
        let board = estimate.map(|(board, _)| board);
        let editor = known.and_then(|form| self.editor_for(&item, &form, board, window, cx));
        editor.map_or(InRow::Not, InRow::Editor)
    }

    pub(crate) fn know_form(&mut self, about: FormOf, fields: Vec<FormField>) {
        self.learn_form(about, fields);
    }

    /// Gives every field its place, and a button when it can be changed.
    pub(super) fn place_fields(&mut self, cx: &App) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let is_unfolded = self.unfolded.contains(&open.view.id);
        for field in &content.fields {
            if field.is_in_list() {
                let is_empty = field.value.is_none() && !field.is_always_there();
                open.fields.place(&field.id, is_empty, is_unfolded);
            }
            if matches!(field.how, How::Edit(_) | How::Assignee | How::Plain) {
                open.fields.button(&field.id, cx);
            }
        }
    }

    /// Ends the field that is open when it isn't on the screen any more, because nobody could see
    /// what is wrong with it.
    pub(super) fn finish_hidden(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (Some(in_place), Some(content)) = (&open.fields.in_place, &open.content) else {
            return;
        };
        let is_unfolded = self.unfolded.contains(&open.view.id);
        let is_folded = open.fields.below.contains(&in_place.field) && !is_unfolded;
        if is_folded || content.fields.iter().all(|it| it.id != in_place.field) {
            self.finish(cx);
        }
    }

    /// The newest form that is here for this work item.
    pub(super) fn form_of(&self, store: &Store, item: &WorkItem) -> Option<Form> {
        let about = FormOf::of(item)?;
        self.newest_form(store, &about.space, &about.work_type, is_new(item.id))
    }

    /// The same for all work items of one space and work type.
    pub(super) fn newest_form(
        &self,
        store: &Store,
        space: &str,
        work_type: &str,
        is_new: bool,
    ) -> Option<Form> {
        // Until Jira has it, someone changes what it is made with.
        let purpose = match is_new {
            true => Purpose::Create,
            false => Purpose::Edit,
        };
        let mut stored = store.form(space, work_type, purpose).ok().flatten();
        if let Some(form) = stored.as_mut().filter(|_| is_new) {
            // Those open in the browser, and it has no page yet.
            form.fields.retain(|field| field.kind != FieldKind::Unknown);
        }
        let stored = stored.map(|form| Form {
            fields: form.fields.into(),
            at: form.at,
        });
        if is_new {
            return stored;
        }
        let heard = self.forms.get(&(space.into(), work_type.into())).cloned();
        [stored, heard].into_iter().flatten().max_by_key(|it| it.at)
    }

    /// Asks Jira what someone can change, unless that is here and fresh.
    pub(super) fn ask_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let is_fresh = |at: DateTime<Utc>| (Utc::now() - at).abs() < KEEP;
        if open.fields.has_asked || is_new(open.view.id) || content.form_at.is_some_and(is_fresh) {
            return;
        }
        // While it moves, Jira tells about another space or work type than the copy has.
        if content.closed.is_some() {
            return;
        }
        let Some(about) = FormOf::of(&content.item) else {
            return;
        };
        open.fields.has_asked = true;
        let id = open.view.id;
        let questions = self.questions.clone();
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking = cx.background_spawn(async move {
                let questions = questions.ok_or(ApiError::Offline)?;
                questions.edit_form(id)
            });
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| this.form_came(about, answer, cx));
        });
        open.loading.push(asking);
    }

    /// Asks Jira which fields it shows, unless that is here and fresh.
    pub(super) fn ask_layout(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let known = content.layout.clone();
        let is_fresh = |at: DateTime<Utc>| (Utc::now() - at).abs() < KEEP;
        if open.fields.has_asked_layout
            || is_new(open.view.id)
            || known.setting.is_none()
            || known.at.is_some_and(is_fresh)
            // As with the form, Jira tells about another space or work type while it moves.
            || content.closed.is_some()
        {
            return;
        }
        open.fields.has_asked_layout = true;
        let (id, questions) = (open.view.id, self.questions.clone());
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking = cx.background_spawn(async move {
                let questions = questions.ok_or(ApiError::Offline)?;
                questions.item_layout(id)
            });
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| this.layout_came(known, answer, cx));
        });
        open.loading.push(asking);
    }

    fn layout_came(
        &mut self,
        known: Layout,
        answer: Result<ItemLayout, ApiError>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.open else { return };
        let Some(setting) = known.setting.clone() else {
            return;
        };
        let now = Utc::now();
        let mut heard = Layout {
            at: Some(now),
            ..known
        };
        match answer {
            Ok(fields) => {
                if heard.fields.as_deref() != Some(&fields) {
                    // Every field gets its place again.
                    open.fields.placed.clear();
                    open.fields.below.clear();
                }
                // Without it, Jirst asks again after a restart.
                if let Ok(json) = serde_json::to_string(&(now, &fields))
                    && let Some(store) = self.copy.store.borrow_mut().as_mut()
                {
                    let _ = store.set_setting(&setting, &json);
                }
                heard.fields = Some(Rc::new(fields));
            }
            Err(error) if can_pass(&error) => {
                open.fields.has_asked_layout = false;
                open.is_incomplete = true;
                return;
            }
            // An old one is better than none.
            Err(_) => {}
        }
        self.layouts.insert(setting, heard);
        self.read(cx);
    }

    /// Asks Jira for the estimate that the copy doesn't have. Jira leaves it out of some work
    /// items, and then "None" would be a lie.
    pub(super) fn ask_estimate(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let Some((board, _)) = content.estimate.clone() else {
            return;
        };
        if !content.lacks_estimate || is_new(open.view.id) || open.fields.asking_estimate.is_some()
        {
            return;
        }
        let (id, questions) = (open.view.id, self.questions.clone());
        open.fields.asking_estimate = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking = cx.background_spawn(async move {
                let questions = questions.ok_or(ApiError::Offline)?;
                questions.estimate(id, &board)
            });
            // Without an answer it stays empty. An edit looks at what Jira has first.
            let Ok(estimate) = asking.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.open
                    && open.fields.estimate != Some(estimate)
                {
                    open.fields.estimate = Some(estimate);
                    this.read(cx);
                }
            });
        }));
    }

    /// The work item changed, so its estimate can be another one.
    pub(super) fn ask_estimate_again(&mut self) {
        if let Some(open) = &mut self.open {
            open.fields.asking_estimate = None;
        }
    }

    /// Jira gave a form. Sync stores it a moment later.
    pub(super) fn learn_form(&mut self, about: FormOf, fields: Vec<FormField>) {
        let form = Form {
            fields: fields.into(),
            at: Utc::now(),
        };
        self.forms.insert((about.space, about.work_type), form);
    }

    /// The editor of a field of a work item that is here.
    pub(super) fn editor_for(
        &self,
        item: &WorkItem,
        form: &FormField,
        estimate_of: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FieldEditor>> {
        let names = self.board_area.read(cx).names();
        let value = value_of(item, form, names);
        let about = FormOf::of(item)?;
        let known = Known {
            copy: &self.copy,
            board_area: &self.board_area,
            me: self.me(),
            questions: self.questions.clone(),
        };
        let around = self.open.as_ref().map(|it| it.around.clone());
        let around = around.unwrap_or_default();
        let mut help = Help::read(known, &about, around, cx);
        if form.kind == FieldKind::AtlassianProject {
            help.project_from = self.project_from(item);
        }
        let place = self.place(item, estimate_of, help, cx)?;
        Some(cx.new(|cx| FieldEditor::new(form, &value, place, window, cx)))
    }

    fn project_from(&self, item: &WorkItem) -> Option<String> {
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let site = store.references(RefKind::Field).ok()?;
        Some(project_above(store, &site, item).ok()?.1?.0)
    }

    fn form_came(
        &mut self,
        about: FormOf,
        answer: Result<Vec<FormField>, ApiError>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.open else { return };
        match answer {
            Ok(fields) => {
                open.fields.no_form = None;
                self.learn_form(about, fields);
                self.read(cx);
            }
            Err(error) => {
                open.fields.has_asked = !can_pass(&error);
                open.is_incomplete |= can_pass(&error);
                let has_form = open.content.as_ref().is_some_and(|it| it.form_at.is_some());
                let reason: SharedString = match error {
                    ApiError::Offline => OFFLINE.into(),
                    error => format!(
                        "Jirst doesn't know what you can change here. {}",
                        why(&error)
                    )
                    .into(),
                };
                // An old one is better than none.
                if !has_form {
                    open.fields.no_form = Some(reason);
                }
                cx.notify();
            }
        }
    }

    /// Where the fields of the open work item are. `help` can be only that for texts.
    pub(super) fn place(
        &self,
        item: &WorkItem,
        estimate_of: Option<String>,
        help: Help,
        cx: &App,
    ) -> Option<FieldPlace> {
        let about = FormOf::of(item)?;
        Some(FieldPlace {
            is_subtask: about.is_subtask(self.board_area.read(cx)),
            space: about.space,
            space_key: about.space_key,
            item: Some(item.key.clone()),
            in_panel: true,
            estimate_of,
            help: Rc::new(help),
        })
    }

    /// Opens a field that a key asked for, as soon as Jirst knows that it can be changed.
    pub fn edit_soon(&mut self, field: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        if let Some(closed) = &content.closed {
            open.fields.wanted = None;
            let reason = closed.reason();
            return self.tell(reason.into(), cx);
        }
        if content.form_at.is_some() || open.fields.no_form.is_some() {
            open.fields.wanted = None;
            if !self.edit(field, window, cx) {
                let open = self.open.as_ref();
                let reason = open.and_then(|open| open.fields.no_form.clone());
                let reason = reason.unwrap_or("You can't change this field here".into());
                self.tell(reason, cx);
            }
        } else {
            open.fields.wanted = Some(field);
        }
    }

    /// The form came for a key that was pressed before.
    pub(super) fn edit_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let is_known = open.content.as_ref().is_some_and(|it| it.form_at.is_some());
        if let Some(field) = open.fields.wanted
            && (is_known || open.fields.no_form.is_some())
        {
            // Someone types somewhere else by now.
            if is_typing(window) {
                if let Some(open) = &mut self.open {
                    open.fields.wanted = None;
                }
                return;
            }
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.edit_soon(field, window, cx));
            });
        }
    }

    /// Whether the field that is open can't be saved as it is. It keeps the keyboard then.
    pub(super) fn is_held(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.open.as_ref();
        let Some(open) = open.and_then(|open| open.fields.in_place.as_ref()) else {
            return false;
        };
        let editor = open.editor.clone();
        let is_wrong = editor.update(cx, |it, cx| it.end(cx).is_err() && !it.check(cx));
        if is_wrong {
            editor.focus_handle(cx).focus(window, cx);
        }
        is_wrong
    }

    /// Opens the editor of a field in its place. `false` when it can't be changed here. The one
    /// that is open stays when something is wrong in it.
    pub(super) fn edit(
        &mut self,
        field: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_held(window, cx) {
            return true;
        }
        crate::ui::time_drawn("field", window);
        if field == DESCRIPTION {
            return self.edit_description(window, cx);
        }
        self.finish(cx);
        let Some(content) = self.content() else {
            return false;
        };
        let known = content.fields.iter().find(|it| it.id == field);
        let Some((known, form)) = known.and_then(|it| match &it.how {
            How::Edit(form) => Some((it, form.clone())),
            _ => None,
        }) else {
            return false;
        };
        let estimate_of = known.estimate_of.clone();
        let is_below = self
            .open
            .as_ref()
            .is_some_and(|it| it.fields.is_below(known));
        let id = content.item.id;
        let editor = self.editor_for(&content.item, &form, estimate_of, window, cx);
        let Some(editor) = editor else {
            return false;
        };
        let listening = cx.subscribe_in(&editor, window, move |this, editor, event, window, cx| {
            let left = match event {
                FieldEvent::Changed => return,
                FieldEvent::Cancel => Left::Here,
                FieldEvent::Save(left) => {
                    if let Some(change) = editor.read(cx).change(cx) {
                        this.save(id, change, cx);
                    }
                    *left
                }
            };
            this.left(editor, left, window, cx);
        });
        let Some(open) = &mut self.open else {
            return false;
        };
        if is_below {
            self.unfolded.insert(open.view.id);
        }
        let height = open.fields.heights.get(field);
        open.fields.reveal.set(true);
        open.fields.in_place = Some(InPlace {
            field: field.into(),
            editor,
            height: height.map_or(px(0.), |it| it.get()),
            _listening: listening,
        });
        cx.notify();
        true
    }

    /// The editor is done, and the keyboard goes on.
    fn left(
        &mut self,
        editor: &Entity<FieldEditor>,
        left: Left,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.open else { return };
        // A click can have opened another one.
        let Some(done) = open.fields.in_place.take_if(|it| it.editor == *editor) else {
            return;
        };
        cx.notify();
        if left == Left::Elsewhere {
            // Where the click was, unless that was nowhere.
            if editor.focus_handle(cx).contains_focused(window, cx) {
                self.focus.focus(window, cx);
            }
            return;
        }
        let button = open.fields.buttons.get(&done.field);
        button.unwrap_or(&self.focus).focus(window, cx);
        // From there to what is next, which can be a link too. The button has to be drawn first.
        let go = match left {
            Left::Next => Window::focus_next,
            Left::Previous => Window::focus_prev,
            _ => return,
        };
        window.on_next_frame(move |window, _| {
            window.on_next_frame(go);
        });
    }

    pub(super) fn save(&mut self, item: u64, change: Change, cx: &mut Context<Self>) {
        if let (Change::Estimate { to, .. }, Some(open)) = (&change, &mut self.open) {
            open.fields.estimate = Some(*to);
        }
        let shell = self.shell.clone();
        // The shell reads the panel again.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.edit_in(None, item, change, cx));
        });
    }

    /// Someone goes away from a field without leaving it first, such as with the palette.
    pub(super) fn finish(&mut self, cx: &mut Context<Self>) {
        match self.take_over(cx) {
            Some((item, _, Ok(change))) => self.save(item, change, cx),
            Some((_, name, Err(wrong))) => {
                self.tell(format!("{name} isn't saved. {wrong}").into(), cx);
            }
            None => {}
        }
        let name = self.open.as_ref().and_then(|open| {
            let field = &open.fields.in_place.as_ref()?.field;
            let mut all = open.content.as_ref()?.fields.iter();
            all.find(|it| it.id == *field).map(|it| it.name.clone())
        });
        match self.take_change(cx) {
            Some((item, Ok(change))) => self.save(item, change, cx),
            Some((_, Err(wrong))) => {
                let name = name.unwrap_or("A field".into());
                self.tell(format!("{name} isn't saved. {wrong}").into(), cx);
            }
            None => {}
        }
    }

    /// Why what is in the open field can't be saved. It stays open.
    pub fn check_open(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let open = self.open.as_ref();
        match open.and_then(|open| open.fields.in_place.as_ref()) {
            Some(field) => field.editor.update(cx, |editor, cx| editor.end(cx)),
            None => Ok(()),
        }
    }

    /// Closes the field that is open, and gives what someone changed there, or why that is wrong.
    pub fn take_change(&mut self, cx: &mut Context<Self>) -> Option<(u64, Result<Change, String>)> {
        if let Some((item, _, change)) = self.take_over(cx) {
            return Some((item, change));
        }
        let open = self.open.as_mut()?;
        let done = open.fields.in_place.take()?;
        if let Err(wrong) = done.editor.update(cx, |editor, cx| editor.end(cx)) {
            return Some((open.view.id, Err(wrong)));
        }
        Some((open.view.id, Ok(done.editor.read(cx).change(cx)?)))
    }

    pub(super) fn tell(&self, text: SharedString, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.notify(Notification::info(text), cx);
            });
        });
    }
}

/// The field that decides who can see a work item: a level, or roles in a team-managed space.
pub(super) fn is_lock(kind: &FieldKind) -> bool {
    matches!(kind, FieldKind::Security(_) | FieldKind::Restriction)
}

/// A field with this name in the forms of some sites, and a level as its value.
pub(super) fn is_classification(schema: &Value) -> bool {
    let is_it = |name: &str| {
        let text = schema[name].as_str().unwrap_or_default();
        text.contains("classification")
    };
    ["type", "system", "custom"].into_iter().any(is_it)
}
