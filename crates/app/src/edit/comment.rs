//! Writing a comment: a field for Markdown with buttons above it, and a list of people after `@`.

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyBinding, MouseButton, Pixels, Render, Role, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window, actions, anchored,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, ThemeStyled, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        input::{
            Enter, Escape, IndentInline, InlineToken, InputContent, InputEvent, InputToken,
            MoveDown, MoveUp, OutdentInline, Textarea, TextareaState,
        },
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    api::ApiError,
    ask::{Among, Questions},
    edits::{Change, Edit, EditError, EditState, Person},
    model::WorkItem,
    store::Draft,
};
use serde_json::{Value, json};

use super::{
    LIST, ask,
    assignee::REST,
    markdown::{self, Tool},
    pending::{Act, acts, is_failing, state_text, trouble},
};
use crate::{
    board::BoardArea,
    editor::{is_called, only_known},
    panel::rich_text::{Around, RichText},
    shell::{LocalCopy, Shell},
    shortcuts,
    theme::{ActiveRoles, focus_ring, input_background},
    ui::{chosen, name, person, problem},
};

actions!(jirst, [CommentBold, CommentItalic, CommentLink]);

const CONTEXT: &str = "Comment";
/// How long after the last key a draft is saved.
const SAVE_AFTER: Duration = Duration::from_millis(300);
/// How many lines the field grows to by itself.
const GROWS_TO: usize = 14;
const BEING_SENT: &str = "This comment is on its way. Save again once Jira has it.";
const GONE: &str = "This comment is gone. Save adds your text as a new one.";

/// The buttons above the text: the id, the name and the icon.
const TOOLS: [(&str, &str, IconName, Tool); 9] = [
    ("bold", "Bold", IconName::Bold, Tool::Bold),
    ("italic", "Italic", IconName::Italic, Tool::Italic),
    (
        "strike",
        "Strikethrough",
        IconName::Strikethrough,
        Tool::Strike,
    ),
    ("code", "Code", IconName::Code, Tool::Code),
    ("heading", "Heading", IconName::Heading3, Tool::Heading),
    ("bullets", "Bullet list", IconName::List, Tool::Bullets),
    (
        "numbers",
        "Numbered list",
        IconName::ListOrdered,
        Tool::Numbers,
    ),
    ("quote", "Quote", IconName::TextQuote, Tool::Quote),
    ("link", "Link", IconName::Link, Tool::Link),
];

/// Call it once, when the app starts.
pub fn init(cx: &mut App) {
    let [bold, italic, link] = match cfg!(target_os = "macos") {
        true => ["cmd-b", "cmd-i", "cmd-k"],
        false => ["ctrl-b", "ctrl-i", "ctrl-k"],
    };
    cx.bind_keys([
        KeyBinding::new(bold, CommentBold, Some(CONTEXT)),
        KeyBinding::new(italic, CommentItalic, Some(CONTEXT)),
        KeyBinding::new(link, CommentLink, Some(CONTEXT)),
    ]);
}

/// What a comment is about, and what the field needs from the window.
#[derive(Clone)]
pub struct About {
    pub shell: WeakEntity<Shell>,
    pub copy: LocalCopy,
    pub board_area: Entity<BoardArea>,
    pub questions: Option<Arc<dyn Questions>>,
    pub item: u64,
}

#[derive(Clone)]
pub enum Purpose {
    New,
    /// One of your own.
    Change(Before),
    /// Goes with a move. The form sends it, and keeps no draft.
    Move {
        text: String,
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
    /// Someone is done with the field, without saving.
    Left,
}

/// How it is going with a comment that Jira doesn't have yet.
pub(crate) struct CommentState {
    pub line: AnyElement,
    /// It goes by itself, so a few words are enough.
    pub is_quiet: bool,
    pub can_change: bool,
}

/// The list below an `@`.
struct People {
    /// Where the `@` is.
    from: usize,
    typed: String,
    found: Vec<Person>,
    note: Option<&'static str>,
    chosen: usize,
    scroll: ScrollHandle,
}

pub struct CommentEditor {
    about: About,
    purpose: Purpose,
    input: Entity<TextareaState>,
    /// The text and caret that everything below is about.
    text: SharedString,
    caret: usize,
    /// The text before someone changed it.
    start: SharedString,
    /// What the local copy has as the draft.
    drafted: SharedString,
    /// An empty field for a new comment is one line until someone goes there.
    is_open: bool,
    /// How the text will look, while someone wants to see that.
    preview: Option<Rc<[Block]>>,
    /// The keyboard is there while the text isn't.
    preview_focus: FocusHandle,
    /// How high the text was, so the preview isn't lower.
    text_height: Rc<Cell<Pixels>>,
    problem: Option<SharedString>,
    /// The key of the work item and who Jirst knows, once someone types an `@`.
    known: Option<(String, Vec<Person>)>,
    people: Option<People>,
    /// The `@` whose list was closed.
    dismissed: Option<usize>,
    /// Where an `@` is and what came after it, when Jira found nobody. More letters don't help.
    nobody: Option<(usize, String)>,
    /// Where the list goes, in the last frame.
    anchor: Option<Bounds<Pixels>>,
    /// Saved, so a second press does nothing.
    is_done: bool,
    asking: Task<()>,
    saving: Task<()>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<CommentEvent> for CommentEditor {}

impl Focusable for CommentEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// Where the draft of a new comment is, or of a change to this one.
pub fn place_of(id: Option<&str>) -> String {
    match id {
        Some(id) => format!("comment:{id}"),
        None => "comment".into(),
    }
}

/// Next to the draft of a change: what the comment was. So a change that someone made elsewhere in
/// the meantime isn't lost, also after a restart.
const WAS: &str = ":was";

/// The comments that someone was changing, from the drafts.
pub fn unfinished(copy: &LocalCopy, item: u64) -> Vec<Before> {
    let store = copy.store.borrow();
    let Some(store) = store.as_ref() else {
        return Vec::new();
    };
    let places = store.draft_places(item).unwrap_or_default();
    let all = places.iter().filter_map(|place| {
        let id = place.strip_prefix("comment:")?;
        let was = store.draft(item, &format!("{place}{WAS}")).ok()??;
        let Draft::Document(was) = was else {
            return None;
        };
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

/// Asks before something goes that can't come back.
pub fn confirm(
    title: &'static str,
    yes: &'static str,
    act: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let act = Rc::new(act);
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let act = act.clone();
        let buttons = DialogButtonProps::default()
            .ok_text(yes)
            .ok_variant(ButtonVariant::Danger);
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title(title)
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
        let start: SharedString = match &purpose {
            Purpose::New => "".into(),
            Purpose::Change(before) => {
                let text = adf::to_markdown(&before.body);
                text.unwrap_or_else(|| adf::plain(&before.body)).into()
            }
            Purpose::Move { text } => text.clone().into(),
        };
        let draft = match &purpose {
            Purpose::New => Some(place_of(None)),
            Purpose::Change(before) => Some(place_of(Some(&before.id))),
            Purpose::Move { .. } => None,
        };
        let draft = draft.and_then(|place| {
            let store = about.copy.store.borrow();
            match store.as_ref()?.draft(about.item, &place).ok()?? {
                Draft::Markdown(text) => Some(SharedString::from(text)),
                Draft::Document(document) => adf::to_markdown(&document).map(Into::into),
            }
        });
        let text = draft.unwrap_or_else(|| start.clone());
        let is_open = !matches!(purpose, Purpose::New) || !text.is_empty();
        let hint = match &purpose {
            Purpose::New => "Add a comment…",
            _ => "",
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(if is_open { 3 } else { 1 }, GROWS_TO)
                .placeholder(hint)
                .default_value(text.clone())
        });
        let following = cx.observe_in(&input, window, |this, _, _, cx| this.follow(cx));
        let events = cx.subscribe(&input, |this: &mut Self, _, event, cx| match event {
            InputEvent::Focus => this.open(cx),
            InputEvent::Blur => {
                this.close_people(cx);
                this.save_draft();
            }
            _ => {}
        });
        let closing = cx.on_release(|this, _| this.save_draft());
        let mut editor = CommentEditor {
            about,
            purpose,
            input,
            drafted: text.clone(),
            text,
            caret: 0,
            start,
            is_open,
            preview: None,
            preview_focus: cx.focus_handle().tab_stop(true),
            text_height: Rc::default(),
            problem: None,
            known: None,
            people: None,
            dismissed: None,
            nobody: None,
            anchor: None,
            is_done: false,
            asking: Task::ready(()),
            saving: Task::ready(()),
            _subscriptions: [following, events, closing],
        };
        editor.show_mentions(cx);
        editor
    }

    /// `None` when there is nothing to say.
    pub fn body(&self) -> Option<Value> {
        let text = self.text.trim();
        (!text.is_empty()).then(|| adf::from_markdown(text))
    }

    /// Whether someone typed something that isn't anywhere else.
    pub fn is_changed(&self) -> bool {
        self.text != self.start
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The comment that this changes.
    pub fn before(&self) -> Option<&Before> {
        match &self.purpose {
            Purpose::Change(before) => Some(before),
            _ => None,
        }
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
        if self.is_changed() {
            self.drafted = self.start.clone();
            self.save_draft();
        }
        cx.notify();
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.open(cx);
        // A click on a button that goes away would take the keyboard along.
        let input = self.input.focus_handle(cx);
        input.focus(window, cx);
        let end = self.text.len();
        if self.caret == 0 {
            self.input
                .update(cx, |input, cx| input.set_selected_range(end..end, cx));
        }
    }

    /// Makes room for more than one line, and shows the buttons.
    fn open(&mut self, cx: &mut Context<Self>) {
        self.set_open(true, cx);
    }

    fn set_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        if self.is_open != is_open {
            self.is_open = is_open;
            let least = if is_open { 3 } else { 1 };
            self.input
                .update(cx, |input, cx| input.set_auto_grow(least, GROWS_TO, cx));
            if is_open {
                cx.emit(CommentEvent::Opened);
            }
            cx.notify();
        }
    }

    // The draft.

    fn write_draft(&self, place: &str, text: Option<&str>) {
        let mut store = self.about.copy.store.borrow_mut();
        let Some(store) = store.as_mut() else { return };
        let item = self.about.item;
        let was = self.before().map(|before| {
            Draft::Document(json!({
                "body": before.body,
                "only_for": before.only_for.as_deref(),
                "others": before.others,
            }))
        });
        let was = was.filter(|_| text.is_some());
        let text = text.map(|text| Draft::Markdown(text.into()));
        // Without it, the text is still in the field.
        if self.before().is_some() {
            let _ = store.set_draft(item, &format!("{place}{WAS}"), was.as_ref());
        }
        let _ = store.set_draft(item, place, text.as_ref());
    }

    /// Without waiting until someone stops typing.
    pub fn save_draft(&mut self) {
        self.saving = Task::ready(());
        if self.text == self.drafted || matches!(self.purpose, Purpose::Move { .. }) {
            return;
        }
        let place = place_of(self.before().map(|it| &*it.id));
        let has_draft = self.is_changed() && !self.text.trim().is_empty();
        self.write_draft(&place, has_draft.then_some(&*self.text));
        self.drafted = self.text.clone();
    }

    /// Jira gave a new work item its real id. Its drafts in the local copy moved along, except one
    /// that was saved in the meantime.
    pub fn is_real(&mut self, id: u64) {
        self.about.item = id;
        self.drafted = self.start.clone();
        self.save_draft();
    }

    fn forget_draft(&mut self) {
        self.saving = Task::ready(());
        if !matches!(self.purpose, Purpose::Move { .. }) {
            self.write_draft(&place_of(self.before().map(|it| &*it.id)), None);
            self.drafted = self.text.clone();
        }
    }

    // The text.

    /// The input says only that something about it changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let (text, caret) = (input.value(), input.cursor());
        let is_composing = input.is_composing();
        if text == self.text {
            if caret != self.caret {
                self.caret = caret;
                let from = markdown::mention_before(&self.text, caret);
                if self.people.as_ref().map(|it| it.from) != from {
                    self.close_people(cx);
                }
                cx.notify();
            }
            return;
        }
        (self.text, self.caret) = (text, caret);
        self.problem = None;
        self.show_mentions(cx);
        // An input method shows a list of its own.
        if is_composing {
            self.close_people(cx);
        } else {
            self.find_people(cx);
        }
        if !matches!(self.purpose, Purpose::Move { .. }) {
            self.saving = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                let _ = this.update(cx, |this, _| this.save_draft());
            });
        }
        cx.emit(CommentEvent::Changed);
        cx.notify();
    }

    /// Makes one piece with a name of every mention.
    fn show_mentions(&mut self, cx: &mut Context<Self>) {
        let mut content = InputContent::new(self.text.clone());
        for mention in markdown::mentions(&self.text) {
            let part = self.text[mention.range.clone()].to_string();
            let token = InlineToken::new(mention.id, part).with_label(mention.name);
            // What can't be shown as one piece stays Markdown.
            if let Ok(more) = content.clone().with_token(mention.range, token) {
                content = more;
            }
        }
        self.input.update(cx, |input, cx| {
            // Not while the caret is in one, such as halfway typing it.
            let _ = input.set_tokens(content, cx);
        });
    }

    fn use_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.input.focus_handle(cx).focus(window, cx);
        self.input.update(cx, |input, cx| {
            let edited = markdown::apply(tool, &input.value(), input.selected_range());
            input.set_selected_range(edited.range, cx);
            input.replace(edited.text, window, cx);
            input.set_selected_range(edited.select, cx);
        });
        cx.notify();
    }

    fn start_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.dismissed = None;
        self.input.focus_handle(cx).focus(window, cx);
        self.input.update(cx, |input, cx| {
            // After what is selected, not in its place.
            let end = input.selected_range().end;
            input.set_selected_range(end..end, cx);
            let text = input.value();
            let before = text[..end].chars().next_back();
            let is_free = before.is_none_or(char::is_whitespace);
            input.replace(if is_free { "@" } else { " @" }, window, cx);
        });
    }

    fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_people(cx);
        match self.preview.take() {
            Some(_) => self.input.focus_handle(cx).focus(window, cx),
            None => {
                let body = self.body().unwrap_or_default();
                self.preview = Some(adf::read(&body).into());
                // Letters are shortcuts for what is around the field.
                self.preview_focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    // Mentions.

    fn close_people(&mut self, cx: &mut Context<Self>) {
        self.asking = Task::ready(());
        if self.people.take().is_some() {
            cx.notify();
        }
    }

    fn load_known(&mut self, cx: &App) -> Option<&(String, Vec<Person>)> {
        if self.known.is_none() {
            let store = self.about.copy.store.borrow();
            let store = store.as_ref()?;
            let key = store.key_of(self.about.item).ok()??;
            let item = store.work_item(&key).ok()??;
            let people = known_people(&item, self.about.board_area.read(cx));
            self.known = Some((key, people));
        }
        self.known.as_ref()
    }

    fn find_people(&mut self, cx: &mut Context<Self>) {
        let was = self.people.take();
        self.asking = Task::ready(());
        let Some(from) = markdown::mention_before(&self.text, self.caret) else {
            (self.dismissed, self.nobody) = (None, None);
            return;
        };
        if self.dismissed == Some(from) {
            return;
        }
        let typed = self.text[from + 1..self.caret].trim().to_lowercase();
        let Some((key, known)) = self.load_known(cx) else {
            return;
        };
        let key = key.clone();
        let fits = |it: &&Person| is_called(it, &typed);
        let mut found: Vec<Person> = known.iter().filter(fits).cloned().collect();
        // Those of the last answer stay, until there is a new one.
        for person in was.iter().filter(|it| it.from == from).flat_map(|it| {
            let people = it.found.iter();
            people.filter(fits)
        }) {
            if !found.iter().any(|it| it.id == person.id) {
                found.push(person.clone());
            }
        }
        let is_nobody = self
            .nobody
            .as_ref()
            .is_some_and(|(at, text)| *at == from && typed.starts_with(text));
        // Jira gives nobody for nothing.
        let asks = !typed.is_empty() && !is_nobody;
        // Someone who writes "@home is where" isn't looking for anybody.
        let is_name = !found.is_empty() || !typed.contains(char::is_whitespace);
        self.people = Some(People {
            from,
            note: match asks {
                true => is_name.then_some("Looking in Jira…"),
                false => (found.is_empty() && is_name).then_some("Nobody found"),
            },
            typed: typed.clone(),
            found,
            chosen: 0,
            scroll: ScrollHandle::new(),
        });
        if !asks {
            return;
        }
        let questions = self.about.questions.clone();
        self.asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let question = move |jira: &dyn Questions| jira.mentionable(Among::Item(&key), &typed);
            let Ok(asking) = this.update(cx, |_, cx| ask(questions, question, cx)) else {
                return;
            };
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| this.answered(answer, cx));
        });
    }

    /// A new question takes the place of the task of the last one, so this is about what is typed.
    fn answered(&mut self, answer: Result<Vec<Person>, ApiError>, cx: &mut Context<Self>) {
        let Some(people) = &mut self.people else {
            return;
        };
        let is_name = !people.typed.contains(char::is_whitespace);
        match answer {
            Ok(more) => {
                // Below those that are there, so nothing moves under the pointer.
                for person in more {
                    match people.found.iter_mut().find(|it| it.id == person.id) {
                        // The local copy doesn't have these.
                        Some(known) => known.email = person.email.or(known.email.take()),
                        None => people.found.push(person),
                    }
                }
                let is_nobody = people.found.is_empty();
                people.note = (is_nobody && is_name).then_some("Nobody found");
                self.nobody = is_nobody.then(|| (people.from, people.typed.clone()));
            }
            Err(error) => {
                let shows = is_name || !people.found.is_empty();
                people.note = shows.then(|| only_known(&error));
            }
        }
        cx.notify();
    }

    /// The list, when there is something to see in it.
    fn list(&self) -> Option<&People> {
        let people = self.people.as_ref();
        people.filter(|it| !it.found.is_empty() || it.note.is_some())
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(people) = self.people.take() else {
            return;
        };
        self.asking = Task::ready(());
        let Some(person) = people.found.get(at) else {
            return;
        };
        let text = markdown::mention(person);
        let range = people.from..self.caret;
        let has_space = self.text[self.caret..].starts_with(char::is_whitespace);
        let token = InlineToken::new(person.id.clone(), text.clone())
            .with_label(format!("@{}", person.name));
        self.input.update(cx, |input, cx| {
            input.begin_undo_group();
            let is_one = input.replace_range_with_token(range.clone(), token, window, cx);
            if is_one.is_err() {
                input.set_selected_range(range, cx);
                input.replace(text, window, cx);
            }
            if !has_space {
                input.insert(" ", window, cx);
            }
            input.end_undo_group();
        });
        cx.notify();
    }

    /// Up or down in the list. Without one the caret moves.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(people) = self.people.as_mut().filter(|it| !it.found.is_empty()) else {
            return;
        };
        cx.stop_propagation();
        let count = people.found.len();
        let step = if down { 1 } else { count - 1 };
        people.chosen = (people.chosen + step) % count;
        people.scroll.scroll_to_item(people.chosen);
        cx.notify();
    }

    // Saving and leaving.

    /// The one who can see a comment that is gone. A new one would be for everyone.
    fn was_only_for(&self) -> Option<&SharedString> {
        let before = self.before().filter(|it| it.is_gone)?;
        before.only_for.as_ref()
    }

    fn can_save(&self) -> bool {
        !self.is_done && !self.text.trim().is_empty() && self.was_only_for().is_none()
    }

    pub fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.purpose, Purpose::Move { .. }) {
            return cx.emit(CommentEvent::Send);
        }
        if !self.can_save() {
            return;
        }
        // The panel shows the comment right away, and looks at this one while it does.
        let this = cx.entity();
        let window = self
            .about
            .shell
            .read_with(cx, |shell, _| shell.window_handle());
        let Ok(window) = window else { return };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                CommentEditor::save_now(&this, window, cx);
            });
        });
    }

    fn save_now(this: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let editor = this.read(cx);
        let Some(body) = editor.body().filter(|_| editor.can_save()) else {
            return;
        };
        let change = match &editor.purpose {
            Purpose::Change(before) if !before.is_gone => {
                editor.is_changed().then(|| Change::EditComment {
                    id: before.id.clone(),
                    from: before.body.clone(),
                    to: body,
                })
            }
            _ => Some(Change::AddComment { body }),
        };
        let (shell, item) = (editor.about.shell.clone(), editor.about.item);
        let place = place_of(editor.before().map(|it| &*it.id));
        let saved = match change {
            Some(change) => {
                shell.update(cx, |shell, cx| shell.save_comment(item, change, &place, cx))
            }
            None => Ok(Ok(())),
        };
        // The main window is closed.
        let Ok(saved) = saved else { return };
        this.update(cx, |this, cx| match saved {
            Ok(()) => {
                this.forget_draft();
                match this.purpose {
                    Purpose::New => {
                        this.empty(window, cx);
                    }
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
        self.preview = None;
        self.close_people(cx);
        if self.before().is_some() || self.text.trim().is_empty() {
            self.leave(window, cx);
            return;
        }
        let this = cx.weak_entity();
        let discard = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.empty(window, cx);
                this.forget_draft();
                cx.emit(CommentEvent::Left);
            });
        };
        confirm("Discard your comment?", "Discard", discard, window, cx);
    }

    /// Escape. `false` when it's for what is around the field.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.list().is_some() {
            self.dismissed = self.people.as_ref().map(|it| it.from);
            self.close_people(cx);
            return true;
        }
        if self.preview.is_some() {
            self.toggle_preview(window, cx);
            return true;
        }
        match self.purpose {
            Purpose::Move { .. } => return false,
            Purpose::New => {
                self.save_draft();
                if self.text.trim().is_empty() {
                    self.set_open(false, cx);
                }
                cx.emit(CommentEvent::Left);
            }
            Purpose::Change(_) if self.is_changed() => {
                let this = cx.weak_entity();
                let discard = move |_: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.discard(cx));
                };
                confirm("Discard your changes?", "Discard", discard, window, cx);
            }
            Purpose::Change(_) => self.discard(cx),
        }
        true
    }

    /// Ready for the next new comment.
    fn empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        // The input tells it later, and a second press can come before that.
        self.text = "".into();
        self.drafted = "".into();
        self.caret = 0;
        (self.dismissed, self.nobody) = (None, None);
        self.close_people(cx);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.set_open(false, cx);
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.forget_draft();
        self.is_done = true;
        cx.emit(CommentEvent::Left);
    }

    // How it looks.

    /// Where the list goes follows the text of this frame.
    fn after_text(this: &WeakEntity<Self>, window: &mut Window, cx: &mut App) {
        let Some(this) = this.upgrade() else { return };
        let editor = this.read(cx);
        let anchor = editor.list().and_then(|people| {
            let from = people.from;
            editor.input.read(cx).range_to_bounds(&(from..from))
        });
        if anchor.is_some() && anchor != editor.anchor {
            window.on_next_frame(move |_, cx| {
                this.update(cx, |this, cx| {
                    this.anchor = anchor;
                    cx.notify();
                });
            });
        }
    }

    fn draw_people(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let people = self.list()?;
        let anchor = self.anchor?;
        let roles = cx.roles();
        let rows = people.found.iter().enumerate().map(|(at, it)| {
            let is_chosen = at == people.chosen;
            let mut others = people.found.iter();
            let is_double = others.any(|other| other.name == it.name && other.id != it.id);
            let email = it.email.clone().filter(|_| is_double);
            let label = match &email {
                Some(email) => format!("{}, {email}", it.name),
                None => it.name.clone(),
            };
            h_flex()
                .id(("mention", at))
                .role(Role::ListBoxOption)
                .aria_label(label)
                .aria_selected(is_chosen)
                .when(is_chosen, |row| {
                    row.bg(roles.selected).aria_active_descendant()
                })
                .min_h_8()
                .px_2()
                .gap_2()
                .flex_shrink_0()
                .rounded(cx.theme().radius)
                .cursor_pointer()
                // A list that opens under a mouse that lies still doesn't change.
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(people) = &mut this.people
                        && people.chosen != at
                    {
                        people.chosen = at;
                        cx.notify();
                    }
                }))
                .child(person(Some(it.name.clone().into()), cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(name("mentioned", it.name.clone()))
                        .children(email.map(|email| {
                            let small = div().text_xs().text_color(roles.text_muted);
                            small.child(name("email", email))
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.pick(at, window, cx)))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let has_rows = !rows.is_empty();
        let list = v_flex()
            .id("mentions")
            .role(Role::ListBox)
            .aria_label("People to mention")
            .max_h(px(280.))
            .p_1()
            .overflow_y_scroll()
            .track_scroll(&people.scroll)
            .children(rows)
            .test_support();
        let list = v_flex()
            .occlude()
            .popover_style(cx)
            .w(LIST)
            .text_sm()
            // The focus stays in the text.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .when(has_rows, |all| all.child(list))
            .children(people.note.map(|text| super::note(text, cx)));
        let list = anchored()
            .attach(anchor, gpui_kit::Anchor::BottomLeft)
            .offset(point(px(0.), px(4.)))
            .snap_to_window_with_margin(px(8.))
            .child(list);
        Some(deferred(list).with_priority(1).into_any_element())
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tools = TOOLS.map(|(id, name, icon, tool)| {
            let button = Button::new(id).ghost().small().icon(icon);
            let button = match tool {
                Tool::Bold => button.tooltip_with_action(name, &CommentBold, Some(CONTEXT)),
                Tool::Italic => button.tooltip_with_action(name, &CommentItalic, Some(CONTEXT)),
                Tool::Link => button.tooltip_with_action(name, &CommentLink, Some(CONTEXT)),
                _ => button.tooltip(name),
            };
            button
                .accessibility_label(name)
                .on_click(cx.listener(move |this, _, window, cx| this.use_tool(tool, window, cx)))
        });
        let mention = Button::new("mention-someone")
            .ghost()
            .small()
            .icon(IconName::AtSign)
            .tooltip("Mention someone (@)")
            .accessibility_label("Mention someone")
            .on_click(cx.listener(|this, _, window, cx| this.start_mention(window, cx)));
        let is_on = self.preview.is_some();
        let preview = chosen(Button::new("preview"), is_on, cx)
            .toggled(is_on)
            .ghost()
            .small()
            .icon(IconName::Eye)
            .tooltip("Preview")
            .accessibility_label("Preview")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_preview(window, cx)));
        h_flex()
            .id("comment-toolbar")
            .role(Role::Toolbar)
            .aria_label("Formatting")
            .flex_wrap()
            .gap_0p5()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.roles().line)
            .children(tools)
            .child(mention)
            .child(div().flex_1())
            .child(preview)
    }
}

impl Render for CommentEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let is_focused = self.input.focus_handle(cx).is_focused(window)
            || (self.preview.is_some() && self.preview_focus.is_focused(window));
        let (id, label): (SharedString, &str) = match &self.purpose {
            Purpose::New => ("write-comment".into(), "Add a comment"),
            Purpose::Change(it) => (
                format!("change-comment-{}", it.id).into(),
                "Change your comment",
            ),
            Purpose::Move { .. } => ("comment-with-move".into(), "Comment"),
        };
        // The focus is in the text, so only its name can tell who is chosen.
        let label = match self
            .list()
            .and_then(|it| Some((it, it.found.get(it.chosen)?)))
        {
            Some((people, who)) => {
                let (at, count) = (people.chosen + 1, people.found.len());
                format!("{label}. {}, {at} of {count}", who.name)
            }
            None => label.into(),
        };
        let this = cx.weak_entity();
        let after = canvas(
            |_, _, _| (),
            move |_, (), window, cx| CommentEditor::after_text(&this, window, cx),
        );
        let text = match &self.preview {
            Some(blocks) => div()
                .id("preview-of-comment")
                // The keys of the text, such as Escape and Ctrl+Enter, and no shortcuts.
                .key_context("Input")
                .track_focus(&self.preview_focus)
                .role(Role::Group)
                .aria_label("Preview")
                .min_h(self.text_height.get())
                // As in the input.
                .px(px(10.))
                .py_2()
                .map(|it| match blocks.is_empty() {
                    true => it
                        .text_sm()
                        .text_color(roles.text_muted)
                        .child("Nothing to show yet"),
                    false => {
                        let around = Rc::new(Around::default());
                        it.child(RichText::new("comment-preview", blocks.clone(), around))
                    }
                })
                .into_any_element(),
            None => {
                let height = self.text_height.clone();
                let text = Textarea::new(&self.input)
                    .appearance(false)
                    .aria_label(label)
                    // As a mention looks once it is saved.
                    .token(|token, _, cx| {
                        let back = cx.roles().hover;
                        InputToken::new(token)
                            .when(!token.is_selected(), |it| it.bg(back).border_color(back))
                    })
                    .text_sm();
                div()
                    .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                    .child(text)
                    .into_any_element()
            }
        };
        let is_move = matches!(self.purpose, Purpose::Move { .. });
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
                .text_color(roles.text_muted)
                .child(text)
                .test_support()
        });
        let problem = self.problem.clone().map(|text| {
            let line = div().id("comment-problem").role(Role::Alert);
            line.aria_label(text.clone())
                .child(problem(text, cx))
                .test_support()
        });
        let buttons = (self.is_open && !is_move).then(|| {
            let save = Button::new("save-comment")
                .primary()
                .label("Save")
                .tooltip("Save (Ctrl+Enter)")
                .disabled(!self.can_save())
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            let id = match self.before() {
                Some(_) => "cancel-comment",
                None => "cancel-new-comment",
            };
            let cancel = Button::new(id)
                .label("Cancel")
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
            h_flex().gap_2().child(save).child(cancel)
        });
        let toolbar = self.is_open.then(|| self.toolbar(cx));
        let field = v_flex()
            .relative()
            .w_full()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.line_input)
            .bg(input_background(cx))
            .text_color(roles.text)
            .children(toolbar)
            .child(text)
            // Drawn after the text, whose place it asks.
            .child(after.absolute().inset_0())
            .children(self.draw_people(cx))
            .when(is_focused, |field| {
                field.child(focus_ring(roles.accent_text, cx))
            });
        v_flex()
            .id(id)
            .key_context(CONTEXT)
            .w_full()
            .gap_2()
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                // Then it belongs to the input method.
                if this.input.read(cx).is_composing() {
                    return;
                }
                let chosen = this.list().filter(|it| !it.found.is_empty());
                match chosen.map(|it| it.chosen) {
                    _ if enter.secondary => this.save(window, cx),
                    Some(at) if !enter.shift => this.pick(at, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                let chosen = this.list().filter(|it| !it.found.is_empty());
                match chosen.map(|it| it.chosen) {
                    Some(at) => this.pick(at, window, cx),
                    None => window.focus_next(cx),
                }
            }))
            .capture_action(cx.listener(|_, _: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                let is_composing = this.input.read(cx).is_composing();
                if !is_composing && this.leave(window, cx) {
                    cx.stop_propagation();
                }
            }))
            // The same key while the keyboard is on a button.
            .on_action(cx.listener(|this, _: &shortcuts::Close, window, cx| {
                if !this.leave(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CommentBold, window, cx| {
                this.use_tool(Tool::Bold, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CommentItalic, window, cx| {
                this.use_tool(Tool::Italic, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CommentLink, window, cx| {
                this.use_tool(Tool::Link, window, cx);
            }))
            .children(gone)
            .child(field)
            .children(problem)
            .children(buttons)
            .test_support()
    }
}

impl Shell {
    /// Saves a comment, shows it and sends it, or says why it can't be saved.
    fn save_comment(
        &mut self,
        item: u64,
        change: Change,
        place: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let item = self.id_now(item);
        // Together, so what was sent can't come back as a draft.
        let drafts = [place, &format!("{place}{WAS}")];
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.add_edit_of_draft(item, change, &drafts, Utc::now()),
            None => return Err("Jirst is closing".into()),
        };
        saved.map_err(|error| match error {
            EditError::BeingSent => BEING_SENT.to_string(),
            error => format!("This isn't saved. {error}"),
        })?;
        self.edited(item, None, cx);
        Ok(())
    }

    /// The edit behind a comment that Jira doesn't have yet, by the id that the local copy gave it.
    fn new_comment(&self, id: &str) -> Option<&Edit> {
        let id: i64 = id.strip_prefix("edit-")?.parse().ok()?;
        self.editing.edits.iter().find(|it| it.id == id)
    }

    /// How it is going with a comment that Jira doesn't have yet, with what someone can do when it
    /// doesn't go by itself.
    pub(crate) fn comment_state(&self, id: &str, cx: &mut Context<Self>) -> Option<CommentState> {
        let edit = self.new_comment(id)?;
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
            _ => String::new(),
        };
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{key}-comment-{edit_id}")))
                .small()
                .label(text)
                .accessibility_label(format!("{text}: {start}"))
        };
        let copy = needs_you.then(|| {
            let body = match &edit.change {
                Change::AddComment { body } => body.clone(),
                _ => Value::Null,
            };
            button("copy", "Copy text").on_click(move |_, _, cx| {
                let text = adf::to_markdown(&body).unwrap_or_else(|| adf::plain(&body));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            })
        });
        let mut buttons: Vec<Button> = acts
            .into_iter()
            .map(|act| {
                let (key, text) = match act {
                    Act::Retry(text) => ("retry", text),
                    Act::Discard(text) => ("discard", text),
                    Act::FillIn => ("fill-in", "Fill in"),
                    Act::Change => ("change", "Change"),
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
