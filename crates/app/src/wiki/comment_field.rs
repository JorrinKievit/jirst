//! The field for writing or changing a comment. What someone types is stored for each place, so it
//! is still there after a restart.

use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, MouseButton, Render,
    Role, SharedString, Subscription, Window,
    base::{GlobalState, TestSupportExt},
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{adf, wiki::comments::Words};
use serde_json::{Value, json};

use super::{
    halves::{Halves, Key},
    page::PageView,
};
use crate::{
    edit::comment::{DISCARD, confirm},
    editor::{self, RichText, RichTextEvent},
    shortcuts, ui,
};

/// Where a comment goes.
#[derive(Clone, PartialEq)]
pub enum Place {
    /// Below the page.
    New,
    /// On these words of the page.
    Words(Box<Words>),
    /// Below this one.
    Answer(u64),
    /// In the place of this one, which had this text then.
    Edit(u64, Value),
}

impl Place {
    /// Its name in the copy. The id of a comment stands between spaces.
    fn key(&self) -> String {
        match self {
            Place::New => "new".into(),
            Place::Words(_) => "words".into(),
            Place::Answer(id) => format!("answer {id}"),
            Place::Edit(id, _) => format!("edit {id}"),
        }
    }

    /// What the copy has of one, with its text. `None` when it can't be read.
    pub fn read(key: &str, half: &Value) -> Option<(Place, Value)> {
        let doc = half.get("doc")?.clone();
        let place = match key.split_once(' ') {
            None if key == "new" => Place::New,
            None if key == "words" => {
                Place::Words(Box::new(serde_json::from_value(half["on"].clone()).ok()?))
            }
            Some(("answer", id)) => Place::Answer(id.parse().ok()?),
            Some(("edit", id)) => Place::Edit(id.parse().ok()?, half["from"].clone()),
            _ => return None,
        };
        Some((place, doc))
    }

    /// The comment that it is about.
    pub fn comment(&self) -> Option<u64> {
        match self {
            Place::Answer(id) | Place::Edit(id, _) => Some(*id),
            Place::New | Place::Words(_) => None,
        }
    }

    pub fn is_same(&self, other: &Place) -> bool {
        self.key() == other.key()
    }

    fn name(&self) -> &'static str {
        match self {
            Place::New => "Add a comment",
            Place::Words(_) => "Comment on these words",
            Place::Answer(_) => "Reply",
            Place::Edit(..) => "Change the comment",
        }
    }
}

pub enum FieldEvent {
    Save,
    /// The keyboard goes back. `is_done` when nothing has to stay of it.
    Left {
        is_done: bool,
    },
}

pub struct CommentField {
    page: u64,
    pub place: Place,
    text: Entity<RichText>,
    /// The buttons show, and there is room for more lines.
    is_open: bool,
    halves: Entity<Halves>,
    /// The number of the text in here. Another one means that this field is old.
    pub seen: u64,
    /// "Watch this page", for whoever says something here for the first time.
    pub watches: Option<bool>,
    /// Someone unticked that.
    is_unticked: bool,
    /// The comment that it is about isn't there any more.
    pub is_gone: bool,
    pub problem: Option<SharedString>,
    _listening: [Subscription; 4],
}

impl EventEmitter<FieldEvent> for CommentField {}

impl CommentField {
    /// `text` is what someone wrote earlier, or the comment that they change.
    pub fn new(
        page: &PageView,
        place: Place,
        text: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommentField {
        let is_open = text.is_some() || place != Place::New;
        let about = editor::About {
            name: place.name().into(),
            hint: match place {
                Place::Answer(_) => "Reply…",
                _ => "Add a comment…",
            }
            .into(),
            people: page.people(cx),
            pictures: page.around.clone(),
            no_files: true,
            item: Some(format!("page {}", page.id)),
            grows: true,
            ..editor::About::default()
        };
        let text = cx.new(|cx| {
            let mut text = RichText::new(text, about, window, cx);
            text.set_small(!is_open, cx);
            text
        });
        let focus = text.focus_handle(cx);
        let listening = [
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                RichTextEvent::Changed => this.changed(cx),
                RichTextEvent::Save => this.save(cx),
                RichTextEvent::Leave => this.leave(window, cx),
                RichTextEvent::Files(_)
                | RichTextEvent::Picture(_)
                | RichTextEvent::SetUp(..)
                | RichTextEvent::Wants(_) => {}
            }),
            cx.on_focus(&focus, window, |this, _, cx| this.set_open(true, cx)),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.halves.update(cx, |halves, cx| halves.store(cx));
            }),
            cx.observe(&page.halves, |_, _, cx| cx.notify()),
        ];
        let halves = page.halves.clone();
        let key = (page.id, place.key());
        let half = halves.read(cx).text(&key);
        let is_unticked = half.is_some_and(|it| it["watch"] == false);
        let seen = halves.read(cx).number(&key);
        CommentField {
            page: page.id,
            place,
            text,
            is_open,
            halves,
            seen,
            is_unticked,
            watches: None,
            is_gone: false,
            problem: None,
            _listening: listening,
        }
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }

    /// `None` when there is nothing to say.
    pub fn body(&self, cx: &App) -> Option<Value> {
        let text = self.text.read(cx);
        (!text.is_empty()).then(|| text.document()).flatten()
    }

    /// Whether someone wrote something that isn't anywhere else.
    pub fn is_changed(&self, cx: &App) -> bool {
        match (&self.place, self.body(cx)) {
            (Place::Edit(_, from), Some(now)) => !adf::same(from, &now),
            (Place::Edit(..), None) => true,
            (_, now) => now.is_some(),
        }
    }

    fn set_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        if self.is_open != is_open {
            self.is_open = is_open;
            self.text
                .update(cx, |text, cx| text.set_small(!is_open, cx));
            cx.notify();
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        // It was sent or thrown away just now.
        if !self.is_open && self.body(cx).is_none() {
            return;
        }
        self.problem = None;
        // The keyboard can still be in it after the last one was sent.
        self.set_open(true, cx);
        self.keep(cx);
        cx.notify();
    }

    /// The words of what someone wrote, with where it goes. `None` when there is nothing to keep.
    fn half(&self, cx: &App) -> Option<Value> {
        let doc = self.body(cx).filter(|_| self.is_changed(cx))?;
        let mut half = match &self.place {
            Place::Words(words) => json!({"doc": doc, "on": words}),
            Place::Edit(_, from) => json!({"doc": doc, "from": from}),
            Place::New | Place::Answer(_) => json!({"doc": doc}),
        };
        if self.watches == Some(false) || self.is_unticked {
            half["watch"] = false.into();
        }
        Some(half)
    }

    /// The text of now is the one to keep.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        let (key, half) = (self.key(), self.half(cx));
        self.seen = self
            .halves
            .update(cx, |halves, cx| halves.set(&key, half, cx));
    }

    pub fn key(&self) -> Key {
        (self.page, self.place.key())
    }

    pub fn is_busy(&self, cx: &App) -> bool {
        self.halves.read(cx).is_busy(&self.key())
    }

    /// Confluence gets it, or someone threw it away. Ready for the next one.
    pub fn empty(&mut self, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.clear(cx));
        self.problem = None;
        self.seen = self.halves.read(cx).number(&self.key());
        self.set_open(false, cx);
        cx.notify();
    }

    /// The comment got its real id.
    pub fn is_now_about(&mut self, id: u64) {
        match &mut self.place {
            Place::Answer(it) | Place::Edit(it, _) => *it = id,
            Place::New | Place::Words(_) => {}
        }
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.is_busy(cx) && !self.is_gone && self.body(cx).is_some()
    }

    /// "Watch this page" shows or goes away.
    pub fn offer_watch(&mut self, offers: bool) {
        if self.watches.is_some() != offers {
            self.watches = offers.then_some(!self.is_unticked);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.can_save(cx) {
            cx.emit(FieldEvent::Save);
        }
    }

    /// Escape. The text of a new comment stays.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_edit = matches!(self.place, Place::Edit(..));
        match self.is_changed(cx) {
            true if is_edit => self.ask_discard("Discard your changes?", window, cx),
            true => cx.emit(FieldEvent::Left { is_done: false }),
            false => {
                self.set_open(self.place != Place::New, cx);
                cx.emit(FieldEvent::Left { is_done: true });
            }
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.is_changed(cx), &self.place) {
            (true, Place::Edit(..)) => self.ask_discard("Discard your changes?", window, cx),
            (true, _) => self.ask_discard("Discard your comment?", window, cx),
            (false, _) => self.leave(window, cx),
        }
    }

    fn ask_discard(&mut self, title: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let discard = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.discard(cx));
        };
        confirm(title, DISCARD, discard, window, cx);
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        let key = self.key();
        self.halves.update(cx, |halves, cx| {
            halves.set(&key, None, cx);
            halves.store(cx);
        });
        self.empty(cx);
        cx.emit(FieldEvent::Left { is_done: true });
    }
}

impl Render for CommentField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gone = self.is_gone.then(|| {
            let text = "This comment is gone. Copy your text to keep it.";
            let line = div().id("comment-is-gone").role(Role::Note);
            line.aria_label(text).text_xs().child(text).test_support()
        });
        let problem = self.problem.clone().map(|text| ui::problem(text, cx));
        let watch = self.watches.filter(|_| self.is_open).map(|on| {
            Checkbox::new("watch-with-comment")
                .label("Watch this page")
                .checked(on)
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    (this.watches, this.is_unticked) = (Some(*on), !on);
                    if this.half(cx).is_some() {
                        this.keep(cx);
                    }
                    cx.notify();
                }))
        });
        let buttons = self.is_open.then(|| {
            let save = Button::new("save-comment")
                .primary()
                .label("Save")
                .tooltip(format!("Save ({})", shortcuts::spoken("secondary-enter")))
                .disabled(!self.can_save(cx))
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
            let cancel = Button::new("cancel-comment")
                .label("Cancel")
                .disabled(self.is_busy(cx))
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(save)
                .child(cancel)
                .children(watch)
        });
        v_flex()
            .id(SharedString::from(format!("write-{}", self.place.key())))
            .test_support()
            .w_full()
            .min_w_0()
            .gap_2()
            // The same key while the keyboard is on a button.
            .on_action(cx.listener(|this, _: &shortcuts::Close, window, cx| this.leave(window, cx)))
            .children(gone)
            // The page around it would take a press as the start of a selection, with the keyboard.
            .child(
                div()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                            // Also when the keyboard was in it already.
                            this.set_open(true, cx);
                        }),
                    )
                    .child(self.text.clone()),
            )
            .children(problem)
            .children(buttons)
    }
}
