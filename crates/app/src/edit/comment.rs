//! Writing a comment or a description: the editor, what becomes of it, and the draft of it.

use std::{collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, Role, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    adf::{self, Inline},
    api::ApiError,
    ask::{Among, Questions},
    editor::Act,
    edits::{Change, Edit, EditError, EditState, Person, entry_words},
    model::WorkItem,
    store::Draft,
};
use serde_json::{Value, json};

use super::pending::{self, acts, is_failing, state_text, trouble};
use crate::{
    board::BoardArea,
    editor::{self, Mentionable, RichText, RichTextEvent},
    fields::FormOf,
    new_files,
    panel::rich_text::Around,
    shell::{LocalCopy, Shell},
    shortcuts,
    theme::ActiveRoles,
    ui::{problem, wrong_control},
};

/// How long after the last key a draft is saved.
const SAVE_AFTER: Duration = Duration::from_millis(300);
const BEING_SENT: &str = "This comment is on its way. Save again once Jira has it.";
const GONE: &str = "This comment is gone. Save adds your text as a new one.";
/// Where the draft of the description is.
pub const DESCRIPTION: &str = "description";

/// What a text is about, and what the editor needs from the window.
#[derive(Clone)]
pub struct About {
    pub shell: WeakEntity<Shell>,
    pub copy: LocalCopy,
    pub board_area: Entity<BoardArea>,
    pub questions: Option<Arc<dyn Questions>>,
    pub item: u64,
    pub pictures: Rc<Around>,
}

#[derive(Clone)]
pub enum Purpose {
    New,
    Change(Before),
    /// Goes with a move. The form sends it, and keeps no draft.
    Move {
        body: Option<Value>,
    },
    Description {
        /// The name of the field on this site.
        name: String,
        required: bool,
        /// As it was when someone started, and null when it was empty.
        was: Value,
        /// When that was an own change that Jira didn't have yet: what Jira had. If Jira refuses
        /// that change, this is what there is.
        before: Option<Value>,
    },
}

/// The comment that someone changes, as it was when they started.
#[derive(Clone, PartialEq)]
pub struct Before {
    pub id: String,
    pub body: Value,
    /// The role or group that can see it, if not everyone can.
    pub only_for: Option<SharedString>,
    /// The comments that were in Jira when someone started to change one that wasn't. So it is
    /// clear which one is this one when it arrives, also when the clock of this computer is wrong.
    pub others: Vec<String>,
    /// It isn't on the work item any more, so the text becomes a new comment.
    pub is_gone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentEvent {
    Changed,
    /// Ctrl+Enter in the form of a move.
    Send,
    /// The buttons are there now.
    Opened,
    /// It is in the local copy.
    Saved,
    /// Someone is done with it, without saving. In the form of a move: with the form.
    Left,
}

/// How it is going with a comment that Jira doesn't have yet.
pub(crate) struct CommentState {
    pub line: AnyElement,
    /// It goes by itself, so a few words are enough.
    pub is_quiet: bool,
    pub can_change: bool,
}

pub struct CommentEditor {
    about: About,
    purpose: Purpose,
    text: Entity<RichText>,
    /// The document before someone changed it. `None` when it was empty.
    start: Option<Value>,
    /// Something was typed since the draft was saved.
    has_news: bool,
    /// An empty field for a new comment is one line until someone goes there.
    is_open: bool,
    problem: Option<SharedString>,
    /// Saved, so a second press does nothing.
    is_done: bool,
    saving: Task<()>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<CommentEvent> for CommentEditor {}

impl Focusable for CommentEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

/// Where the draft of a new comment is, or of a change to this one.
pub fn place_of(id: Option<&str>) -> String {
    match id {
        Some(id) => format!("comment:{id}"),
        None => "comment".into(),
    }
}

/// Next to the draft of a change: what the text was. So a change that someone made elsewhere in
/// the meantime isn't lost, also after a restart.
const WAS: &str = ":was";

/// What the text was when someone started the draft at this place. `None` without a draft.
fn was_at(copy: &LocalCopy, item: u64, place: &str) -> Option<Value> {
    let store = copy.store.borrow();
    match store
        .as_ref()?
        .draft(item, &format!("{place}{WAS}"))
        .ok()??
    {
        Draft::Document(was) => Some(was),
        Draft::Markdown(_) => None,
    }
}

/// The comments that someone was changing, from the drafts.
pub fn unfinished(copy: &LocalCopy, item: u64) -> Vec<Before> {
    let places = {
        let store = copy.store.borrow();
        let places = store.as_ref().map(|store| store.draft_places(item));
        places.and_then(Result::ok).unwrap_or_default()
    };
    let all = places.iter().filter_map(|place| {
        let id = place.strip_prefix("comment:")?;
        let was = was_at(copy, item, place)?;
        Some(Before {
            id: id.into(),
            body: was["body"].clone(),
            only_for: was["only_for"].as_str().map(|who| who.to_string().into()),
            others: serde_json::from_value(was["others"].clone()).unwrap_or_default(),
            is_gone: false,
        })
    });
    all.collect()
}

/// What the description was when someone started to change it. `None` when nobody did.
pub fn unfinished_description(copy: &LocalCopy, item: u64) -> Option<Value> {
    Some(was_at(copy, item, DESCRIPTION)?["body"].take())
}

/// The words of a description that isn't saved.
pub fn unsaved_words(copy: &LocalCopy, item: u64) -> String {
    let store = copy.store.borrow();
    let draft = store
        .as_ref()
        .and_then(|it| it.draft(item, DESCRIPTION).ok()?);
    match draft {
        Some(Draft::Document(document)) => adf::plain(&document),
        Some(Draft::Markdown(text)) => text,
        None => String::new(),
    }
}

pub fn forget_description(copy: &LocalCopy, item: u64) {
    if let Some(store) = copy.store.borrow_mut().as_mut() {
        for place in [DESCRIPTION.into(), format!("{DESCRIPTION}{WAS}")] {
            // Without it, the draft is only offered again.
            let _ = store.set_draft(item, &place, None);
        }
    }
}

/// The buttons under a question about losing text. "Cancel" could mean either.
pub const DISCARD: (&str, &str) = ("Discard", "Keep editing");
const MISSING: &str = "Fill this in";

/// Asks before something goes that can't come back. With the words for yes and no.
pub fn confirm(
    title: impl Into<SharedString>,
    (yes, no): (&'static str, &'static str),
    act: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, act) = (title.into(), std::rc::Rc::new(act));
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let act = act.clone();
        let buttons = DialogButtonProps::default()
            .ok_text(yes)
            .cancel_text(no)
            .ok_variant(ButtonVariant::Danger);
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title(title.clone())
            .button_props(buttons)
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                // After the dialog gave the keyboard back.
                let act = act.clone();
                window.defer(cx, move |window, cx| act(window, cx));
                true
            })
    });
}

/// Who someone probably means: first the people on this work item, then the others in its space.
fn known_people(item: &WorkItem, area: &BoardArea) -> Vec<Person> {
    let fields = &item.fields;
    let comments = fields["comment"]["comments"].as_array();
    let authors = comments.into_iter().flatten().rev().map(|it| &it["author"]);
    let on_it = ["assignee", "reporter", "creator"].map(|field| &fields[field]);
    let on_it = on_it.into_iter().chain(authors).filter_map(Person::of);
    let mut seen = HashSet::new();
    let all = on_it.chain(area.people_in(&item.space_key));
    all.filter(|it| seen.insert(it.id.clone())).collect()
}

impl CommentEditor {
    pub fn new(
        about: About,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommentEditor {
        let start = match &purpose {
            Purpose::New => None,
            Purpose::Change(before) => Some(before.body.clone()),
            Purpose::Move { body } => body.clone(),
            Purpose::Description { was, .. } => Some(was.clone()),
        };
        let draft = place(&purpose).and_then(|place| {
            let store = about.copy.store.borrow();
            Some(match store.as_ref()?.draft(about.item, &place).ok()?? {
                // From before there was an editor.
                Draft::Markdown(text) => adf::from_markdown(&text),
                Draft::Document(document) => document,
            })
        });
        let is_open = !matches!(purpose, Purpose::New) || draft.is_some();
        let name = match &purpose {
            Purpose::New => "Add a comment",
            Purpose::Change(_) => "Change the comment",
            Purpose::Move { .. } => "Comment",
            Purpose::Description { .. } => "Description",
        };
        let hint = match &purpose {
            Purpose::New => "Add a comment…",
            _ => "Type / to insert something",
        };
        let (item, space) = {
            let store = about.copy.store.borrow();
            let store = store.as_ref();
            let key = store.and_then(|it| it.key_of(about.item).ok()?);
            let now = store.zip(key.as_ref());
            let now = now.and_then(|(store, key)| store.work_item(key).ok()?);
            (key, now.and_then(|it| Some(FormOf::of(&it)?.space)))
        };
        let no_files = space.is_some_and(|it| !new_files::may_attach(&it, &about.copy));
        let looks = editor::About {
            name: name.into(),
            hint: hint.into(),
            pictures: about.pictures.clone(),
            no_files,
            item,
            grows: true,
            ..editor::About::default()
        };
        // As the editor writes it, so what someone didn't touch is the same for sure.
        let start = jirst_core::editor::Editor::new(start.as_ref()).document();
        let first = draft.or_else(|| start.clone());
        let text = cx.new(|cx| {
            let mut text = RichText::new(first.as_ref(), looks, window, cx);
            text.set_small(!is_open, cx);
            text
        });
        let events = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            RichTextEvent::Changed => this.changed(cx),
            RichTextEvent::Save => this.save(window, cx),
            RichTextEvent::Leave => this.leave(window, cx),
            RichTextEvent::Files(_) | RichTextEvent::Picture(_) => {}
        });
        let focus = text.focus_handle(cx);
        let coming = cx.on_focus(&focus, window, |this, _, cx| this.set_open(true, cx));
        let going = cx.on_blur(&focus, window, |this, _, cx| this.save_draft(cx));
        let closing = cx.on_release(|this, cx| this.save_draft(cx));
        let mut editor = CommentEditor {
            about,
            purpose,
            text,
            start,
            has_news: false,
            is_open,
            problem: None,
            is_done: false,
            saving: Task::ready(()),
            _subscriptions: [events, coming, going, closing],
        };
        if is_open {
            editor.find_people(cx);
        }
        editor
    }

    /// Who can be mentioned. Looking them up takes a moment, so not before someone writes.
    fn find_people(&mut self, cx: &mut Context<Self>) {
        let item = {
            let store = self.about.copy.store.borrow();
            store.as_ref().and_then(|store| {
                let key = store.key_of(self.about.item).ok()??;
                store.work_item(&key).ok()?
            })
        };
        let Some(item) = item else { return };
        let (questions, key) = (self.about.questions.clone(), item.key.clone());
        let people = Mentionable {
            known: known_people(&item, self.about.board_area.read(cx)).into(),
            find: Arc::new(move |typed| {
                let questions = questions.as_ref().ok_or(ApiError::Offline)?;
                questions.mentionable(Among::Item(&key), typed)
            }),
        };
        self.text.update(cx, |text, _| text.set_people(people));
    }

    /// `None` when there is nothing to say.
    pub fn body(&self, cx: &App) -> Option<Value> {
        let text = self.text.read(cx);
        (!text.is_empty()).then(|| text.document())?
    }

    /// Whether someone wrote something that isn't anywhere else.
    pub fn is_changed(&self, cx: &App) -> bool {
        match (self.text.read(cx).document(), &self.start) {
            (Some(now), Some(start)) => !adf::same(&now, start),
            (now, start) => now.is_some() != start.is_some(),
        }
    }

    /// As Markdown, which is short.
    #[cfg(test)]
    pub fn text(&self, cx: &App) -> String {
        let document = self.text.read(cx).document().unwrap_or_default();
        adf::to_markdown(&document).unwrap_or_else(|| adf::plain(&document))
    }

    #[cfg(test)]
    pub fn sees_caret(&self, cx: &App) -> bool {
        self.text.read(cx).sees_caret()
    }

    /// As it would be saved.
    #[cfg(test)]
    pub fn document(&self, cx: &App) -> Option<serde_json::Value> {
        self.text.read(cx).document()
    }

    /// The comment that this changes.
    pub fn before(&self) -> Option<&Before> {
        match &self.purpose {
            Purpose::Change(before) => Some(before),
            _ => None,
        }
    }

    /// The description is this now, and `unsent` was there before an own change that is still on
    /// its way. `false` when someone else made it so.
    pub fn follow(&mut self, now: &Value, unsent: Option<Value>, cx: &mut Context<Self>) -> bool {
        let Purpose::Description { was, before, .. } = &mut self.purpose else {
            return true;
        };
        if adf::same(was, now) {
            // Nothing once Jira has it: whoever puts the old text back then is someone else.
            *before = unsent;
            return true;
        }
        if !before.as_ref().is_some_and(|it| adf::same(it, now)) {
            return false;
        }
        // Jira refused the change that someone went on from, or they took it back.
        (*was, *before) = (now.clone(), None);
        self.start = jirst_core::editor::Editor::new(Some(now)).document();
        self.has_news = true;
        self.save_draft(cx);
        true
    }

    /// The comment got its id in Jira, or it is gone.
    pub fn set_before(&mut self, before: Before, cx: &mut Context<Self>) {
        let Purpose::Change(old) = &mut self.purpose else {
            return;
        };
        if *old == before {
            return;
        }
        let old = std::mem::replace(old, before);
        if self.before().is_some_and(|it| it.id != old.id) {
            self.problem = None;
            self.write_draft(&place_of(Some(&old.id)), None);
        }
        // What is next to the draft changes too.
        if self.is_changed(cx) {
            self.has_news = true;
            self.save_draft(cx);
        }
        cx.notify();
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_open(true, cx);
        self.text
            .update(cx, |text, cx| text.go_on_writing(window, cx));
    }

    /// Goes on writing, with a mention of this person.
    pub fn mention(&mut self, person: &Person, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let mention = Inline::Mention {
            id: person.id.clone(),
            name: format!("@{}", person.name),
        };
        self.text.update(cx, |text, cx| {
            if !text.is_empty() {
                text.act(Act::Type(" ".into()), window, cx);
            }
            text.act(Act::Insert(mention), window, cx);
        });
    }

    /// Makes room for more than one line, and shows the buttons.
    fn set_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        if self.is_open == is_open {
            return;
        }
        self.is_open = is_open;
        if is_open {
            self.find_people(cx);
        }
        self.text
            .update(cx, |text, cx| text.set_small(!is_open, cx));
        if is_open {
            cx.emit(CommentEvent::Opened);
        }
        cx.notify();
    }

    // The draft.

    fn write_draft(&self, place: &str, document: Option<Value>) {
        let mut store = self.about.copy.store.borrow_mut();
        let Some(store) = store.as_mut() else { return };
        let item = self.about.item;
        let was = match &self.purpose {
            Purpose::Change(before) => Some(json!({
                "body": before.body,
                "only_for": before.only_for.as_deref(),
                "others": before.others,
            })),
            Purpose::Description { was, .. } => Some(json!({"body": was})),
            Purpose::New | Purpose::Move { .. } => None,
        };
        // Without it, the text is still in the field.
        if let Some(was) = was {
            let was = document.is_some().then_some(Draft::Document(was));
            let _ = store.set_draft(item, &format!("{place}{WAS}"), was.as_ref());
        }
        let draft = document.map(Draft::Document);
        let _ = store.set_draft(item, place, draft.as_ref());
    }

    /// Without waiting until someone stops typing.
    pub fn save_draft(&mut self, cx: &App) {
        self.saving = Task::ready(());
        let Some(place) = place(&self.purpose) else {
            return;
        };
        if self.is_done || !std::mem::take(&mut self.has_news) {
            return;
        }
        let document = match (&self.purpose, self.body(cx)) {
            _ if !self.is_changed(cx) => None,
            // An empty description is something to save too.
            (Purpose::Description { .. }, None) => Some(Value::Null),
            (_, body) => body,
        };
        self.write_draft(&place, document);
    }

    /// Jira gave a new work item its real id. Its drafts in the local copy moved along, except one
    /// that was saved in the meantime.
    pub fn is_real(&mut self, id: u64, cx: &App) {
        self.about.item = id;
        self.has_news |= self.is_changed(cx);
        self.save_draft(cx);
    }

    fn forget_draft(&mut self) {
        (self.saving, self.has_news) = (Task::ready(()), false);
        if let Some(place) = place(&self.purpose) {
            self.write_draft(&place, None);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.has_news = true;
        if !matches!(self.purpose, Purpose::Move { .. }) {
            self.saving = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                let _ = this.update(cx, |this, cx| this.save_draft(cx));
            });
        }
        cx.emit(CommentEvent::Changed);
        cx.notify();
    }

    // Saving and leaving.

    /// The one who can see a comment that is gone. A new one would be for everyone.
    fn was_only_for(&self) -> Option<&SharedString> {
        let before = self.before().filter(|it| it.is_gone)?;
        before.only_for.as_ref()
    }

    /// Someone can empty a description, but a comment has to say something.
    fn can_save(&self, cx: &App) -> bool {
        let is_description = matches!(self.purpose, Purpose::Description { .. });
        let has_text = is_description || !self.text.read(cx).is_empty();
        !self.is_done && has_text && self.was_only_for().is_none()
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.purpose, Purpose::Move { .. }) {
            return cx.emit(CommentEvent::Send);
        }
        if !self.can_save(cx) {
            return;
        }
        if matches!(self.purpose, Purpose::Description { required: true, .. })
            && self.text.read(cx).is_empty()
        {
            self.problem = Some(MISSING.into());
            self.text.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        // The panel shows the text right away, and looks at this one while it does.
        let this = cx.entity();
        let window = self
            .about
            .shell
            .read_with(cx, |shell, _| shell.window_handle());
        let Ok(window) = window else { return };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, _, cx| CommentEditor::save_now(&this, cx));
        });
    }

    fn save_now(this: &Entity<Self>, cx: &mut App) {
        let editor = this.read(cx);
        if !editor.can_save(cx) {
            return;
        }
        let body = editor.body(cx).unwrap_or_default();
        let is_changed = editor.is_changed(cx);
        let change = match &editor.purpose {
            Purpose::Change(before) if !before.is_gone => is_changed.then(|| Change::EditComment {
                id: before.id.clone(),
                from: before.body.clone(),
                to: body,
            }),
            Purpose::Description { name, was, .. } => is_changed.then(|| Change::Field {
                field: DESCRIPTION.into(),
                name: name.clone(),
                from: was.clone(),
                to: body,
            }),
            _ => Some(Change::AddComment { body }),
        };
        let (shell, item) = (editor.about.shell.clone(), editor.about.item);
        let place = place(&editor.purpose).unwrap_or_default();
        let saved = match change {
            Some(change) => shell.update(cx, |shell, cx| shell.save_text(item, change, &place, cx)),
            None => Ok(Ok(())),
        };
        // The main window is closed.
        let Ok(saved) = saved else { return };
        this.update(cx, |this, cx| match saved {
            Ok(()) => {
                this.forget_draft();
                match this.purpose {
                    Purpose::New => this.empty(cx),
                    _ => this.is_done = true,
                }
                cx.emit(CommentEvent::Saved);
            }
            Err(reason) => {
                this.problem = Some(reason.into());
                cx.notify();
            }
        });
    }

    /// "Cancel". Escape keeps the text of a new comment.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.purpose, Purpose::New) || self.text.read(cx).is_empty() {
            return self.leave(window, cx);
        }
        let this = cx.weak_entity();
        let discard = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.empty(cx);
                this.forget_draft();
                cx.emit(CommentEvent::Left);
            });
        };
        confirm("Discard your comment?", DISCARD, discard, window, cx);
    }

    /// Ready for the next new comment.
    fn empty(&mut self, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.clear(cx));
        self.set_open(false, cx);
    }

    /// Escape.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.purpose {
            Purpose::Move { .. } => cx.emit(CommentEvent::Left),
            Purpose::New => {
                self.save_draft(cx);
                if self.text.read(cx).is_empty() {
                    self.set_open(false, cx);
                }
                cx.emit(CommentEvent::Left);
            }
            Purpose::Change(_) | Purpose::Description { .. } if self.is_changed(cx) => {
                let this = cx.weak_entity();
                let discard = move |_: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.discard(cx));
                };
                confirm("Discard your changes?", DISCARD, discard, window, cx);
            }
            Purpose::Change(_) | Purpose::Description { .. } => self.discard(cx),
        }
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.forget_draft();
        self.is_done = true;
        cx.emit(CommentEvent::Left);
    }
}

/// Where its draft is. `None` when it has none.
fn place(purpose: &Purpose) -> Option<String> {
    match purpose {
        Purpose::New => Some(place_of(None)),
        Purpose::Change(before) => Some(place_of(Some(&before.id))),
        Purpose::Move { .. } => None,
        Purpose::Description { .. } => Some(DESCRIPTION.into()),
    }
}

impl Render for CommentEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id: SharedString = match &self.purpose {
            Purpose::New => "write-comment".into(),
            Purpose::Change(it) => format!("change-comment-{}", it.id).into(),
            Purpose::Move { .. } => "comment-with-move".into(),
            Purpose::Description { .. } => "write-description".into(),
        };
        let is_gone = self.before().is_some_and(|it| it.is_gone);
        let gone = is_gone.then(|| {
            let text: SharedString = match self.was_only_for() {
                Some(who) => format!(
                    "This comment is gone. Only {who} could see it, and a new one would be for \
                     everyone. Copy your text to keep it."
                )
                .into(),
                None => GONE.into(),
            };
            let line = div().id("comment-is-gone").role(Role::Note);
            line.aria_label(text.clone())
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text)
                .test_support()
        });
        let is_missing = self.problem.as_deref() == Some(MISSING);
        let problem = self.problem.clone().map(|text| {
            let line = div().id("comment-problem").role(Role::Alert);
            line.aria_label(text.clone())
                .map(|line| match is_missing {
                    true => line.text_xs().text_color(cx.roles().danger).child(text),
                    false => line.child(problem(text, cx)),
                })
                .test_support()
        });
        let text = self.text.clone().into_any_element();
        let text = match is_missing {
            true => {
                let focused = self.text.focus_handle(cx).is_focused(window);
                wrong_control(text, focused, cx).into_any_element()
            }
            false => text,
        };
        let is_move = matches!(self.purpose, Purpose::Move { .. });
        let buttons = (self.is_open && !is_move).then(|| {
            let (save, cancel) = match self.purpose {
                Purpose::Description { .. } => ("save-description", "cancel-description"),
                Purpose::New => ("save-comment", "cancel-new-comment"),
                _ => ("save-comment", "cancel-comment"),
            };
            let save = Button::new(save)
                .primary()
                .label("Save")
                .tooltip("Save (Ctrl+Enter)")
                .disabled(!self.can_save(cx))
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            let cancel = Button::new(cancel)
                .label("Cancel")
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
            h_flex().gap_2().child(save).child(cancel)
        });
        v_flex()
            .id(id)
            .w_full()
            .min_w_0()
            .gap_2()
            // The same key while the keyboard is on a button.
            .on_action(cx.listener(
                move |this, _: &shortcuts::Close, window, cx| match is_move {
                    true => cx.propagate(),
                    false => this.leave(window, cx),
                },
            ))
            .children(gone)
            .child(text)
            .children(problem)
            .children(buttons)
            .test_support()
    }
}

impl Shell {
    /// Saves a text, shows it and sends it, or says why it can't be saved.
    fn save_text(
        &mut self,
        item: u64,
        change: Change,
        place: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let item = self.id_now(item);
        let is_comment = !matches!(change, Change::Field { .. });
        // Together, so what was sent can't come back as a draft.
        let drafts = [place, &format!("{place}{WAS}")];
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.add_edit_of_draft(item, change, &drafts, Utc::now()),
            None => return Err("Jirst is closing".into()),
        };
        saved.map_err(|error| match error {
            EditError::BeingSent if is_comment => BEING_SENT.to_string(),
            error => format!("This isn't saved. {error}"),
        })?;
        self.edited(item, None, cx);
        Ok(())
    }

    /// The edit behind a comment or logged time that Jira doesn't have yet, by the id that the
    /// local copy gave it.
    fn waiting_edit(&self, id: &str) -> Option<&Edit> {
        let id: i64 = id.strip_prefix("edit-")?.parse().ok()?;
        self.editing.edits.iter().find(|it| it.id == id)
    }

    /// How it is going with a comment or logged time that Jira doesn't have yet, with what someone can do when it
    /// doesn't go by itself.
    pub(crate) fn waiting_state(&self, id: &str, cx: &mut Context<Self>) -> Option<CommentState> {
        let edit = self.waiting_edit(id)?;
        let now = Utc::now();
        let needs_you = trouble(edit).is_some();
        let text = match state_text(edit, &self.status, now) {
            // It is on its way, and that is all someone wants to know.
            text if text == "Waiting" => "Sending…".into(),
            text => text,
        };
        let roles = cx.roles();
        let icon = match edit.state {
            EditState::Refused { .. } => {
                Some(Icon::new(IconName::CircleX).text_color(roles.danger))
            }
            _ if needs_you => Some(Icon::new(IconName::TriangleAlert).text_color(roles.warning)),
            _ => None,
        };
        let acts = match needs_you || is_failing(edit, now) {
            true => acts(edit, now),
            false => Vec::new(),
        };
        let edit_id = edit.id;
        // There can be more of these on the screen.
        let start: String = match &edit.change {
            Change::AddComment { body } => adf::plain(body).chars().take(40).collect(),
            Change::LogTime(entry) => entry_words(&entry.json()),
            _ => String::new(),
        };
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{key}-comment-{edit_id}")))
                .small()
                .label(text)
                .accessibility_label(format!("{text}: {start}"))
        };
        let body = match &edit.change {
            Change::AddComment { body } if needs_you => Some(body.clone()),
            _ => None,
        };
        let copy = body.map(|body| {
            button("copy", "Copy text").on_click(move |_, _, cx| {
                let text = adf::to_markdown(&body).unwrap_or_else(|| adf::plain(&body));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            })
        });
        let mut buttons: Vec<Button> = acts
            .into_iter()
            .map(|act| {
                let (key, text) = match act {
                    pending::Act::Retry(text) => ("retry", text),
                    pending::Act::Discard(text) => ("discard", text),
                    pending::Act::FillIn => ("fill-in", "Fill in"),
                    pending::Act::Change => ("change", "Change"),
                };
                button(key, text).on_click(cx.listener(move |this, _, window, cx| {
                    this.act_on(edit_id, act, window, cx);
                }))
            })
            .collect();
        if let Some(copy) = copy {
            buttons.insert(1.min(buttons.len()), copy);
        }
        let line = h_flex()
            .items_start()
            .gap_1p5()
            .text_xs()
            .text_color(if needs_you {
                roles.text
            } else {
                roles.text_muted
            })
            .children(icon.map(|icon| icon.size_3p5().mt_0p5().flex_shrink_0()))
            .child(div().min_w_0().child(text.clone()));
        let state = v_flex()
            .id("comment-state")
            .role(Role::Status)
            .aria_label(text)
            .test_support()
            .gap_2()
            .child(line)
            .when(!buttons.is_empty(), |state| {
                state.child(h_flex().flex_wrap().gap_1().children(buttons))
            });
        Some(CommentState {
            line: state.into_any_element(),
            is_quiet: !needs_you && !is_failing(edit, now),
            can_change: !edit.may_have_arrived && edit.state != EditState::Sent,
        })
    }
}
