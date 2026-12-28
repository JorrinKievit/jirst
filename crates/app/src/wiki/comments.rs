//! Comments of a page: the list below its text, how one looks wherever it is, and likes. The ones
//! on words are in [`super::inline`].

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, PoisonError},
    time::Duration,
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, IntoElement, Pixels, Role, ScrollHandle,
    SharedString, Task, Window,
    assets::IconName,
    base::{TestSupportExt, TextSelection},
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        popover::Popover,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    edits::is_new,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Asked, Comment, Kind, Life, Store, Watched,
        comments::{Shown, Stand, Thread},
        edits::{NotNow, Why, WikiEdit, WikiState},
        links::link_to,
    },
};
use serde_json::{Value, json};

use super::{
    comment_field::{CommentField, FieldEvent, Place},
    edit::{NOT_NOW, as_plain},
    inline,
    page::{PageView, Trouble},
    profile::{Tab, named},
};
use crate::{
    edit::comment::confirm,
    panel::{
        activity::time,
        rich_text::{Commented, RichText},
        time_text,
    },
    theme::ActiveRoles,
    ui::{self, person},
};

/// So many threads show below a page before someone asks for more, and so many come then.
const FEW: usize = 20;
/// How long "Resolved the comment" can be taken back.
const TO_UNDO: Duration = Duration::from_secs(10);
/// A comment that a link goes to can come this many frames later: it can be measured for the first
/// time, and so can what is above it.
const MOST_FRAMES: u8 = 8;
/// A reply is this far to the right.
const REPLY: Pixels = px(32.);

/// Who likes something, on another thread. Tests of the screen answer it themselves.
pub type AskLikers = Arc<dyn Fn(u64) -> Result<Likes, Asked> + Send + Sync>;
/// Accounts with their names.
type Likes = Vec<(String, String)>;

/// The open list of who likes something.
struct Likers {
    of: u64,
    /// `None` while Confluence is asked.
    names: Option<Result<Likes, Asked>>,
    _asking: Task<()>,
}

/// What the copy says about the comments of a page.
pub struct Known {
    threads: Vec<Thread>,
    names: HashMap<String, SharedString>,
    may_write: bool,
    /// Without it, none of them doesn't mean that there are none.
    is_known: bool,
    /// The real ids of what had a temporary one.
    real: HashMap<u64, u64>,
    /// What someone was still writing. Only the first time.
    half: Vec<(String, Value)>,
}

impl Known {
    // ponytail: on the thread of the window, like the page itself. With thousands of comments on
    // one page this has to go to another thread.
    pub fn read(store: &Store, page: u64, talks: &Asks) -> Result<Known, StoreError> {
        let threads = store.threads(page, &talks.me)?;
        let mut names = HashMap::new();
        for it in threads.iter().flat_map(comments) {
            if let Some(by) = &it.comment.by
                && !names.contains_key(by)
                && let Some(name) = store.person(by)?
            {
                names.insert(by.clone(), name.into());
            }
        }
        let mut real = HashMap::new();
        for id in &talks.temporary {
            real.insert(*id, store.real_id(*id)?);
        }
        let is_here = |life| matches!(life, Life::Current);
        let content = store.content(page)?;
        Ok(Known {
            threads,
            names,
            may_write: content.is_some_and(|it| is_here(it.status)) && store.may_comment(page)?,
            is_known: store.knows_comments(page)?,
            real,
            half: match talks.is_first {
                true => store.half_comments(page)?,
                false => Vec::new(),
            },
        })
    }
}

/// What [`Known::read`] has to know.
pub struct Asks {
    me: String,
    temporary: Vec<u64>,
    is_first: bool,
}

pub struct Talks {
    pub all: Vec<Thread>,
    /// What each comment says, by its id.
    texts: HashMap<u64, (Value, Rc<[Block]>)>,
    pub names: HashMap<String, SharedString>,
    my_name: SharedString,
    pub may_write: bool,
    is_read: bool,
    /// Whether Jirst read the comments of this page from Confluence.
    pub is_known: bool,
    /// Those that someone answered.
    answered: HashSet<u64>,
    /// The threads on words that are in the text, in its order.
    pub in_text: Vec<u64>,
    /// Whether this person said something here before.
    has_own: bool,
    /// When this person looked at the page before this time.
    pub since: Option<DateTime<Utc>>,
    pub fields: Vec<Entity<CommentField>>,
    /// These still have to become a field, which takes a window.
    waiting: Vec<(Place, Value)>,
    /// The comment on words whose thread is open, by the id of the first one.
    pub open: Option<u64>,
    /// How the words of each comment look, by its mark.
    pub marks: Rc<RefCell<HashMap<String, Commented>>>,
    /// Of the thread beside the text.
    pub card: FocusHandle,
    pub panel: Option<inline::Panel>,
    pub panel_button: FocusHandle,
    pub card_scroll: ScrollHandle,
    /// For a screen reader: what just happened to a comment.
    pub heard: SharedString,
    /// Where the card was in its column, for when its words aren't drawn.
    pub card_at: Rc<Cell<Pixels>>,
    /// Rows that left the panel while the keyboard can be on one.
    pub lost: Vec<FocusHandle>,
    /// The colours in the text are off.
    pub is_hidden: bool,
    /// Without room beside the words, what is open comes in the panel.
    pub wants_place: bool,
    /// The open thread gets the keyboard.
    pub focuses_thread: bool,
    /// A field that comes gets the keyboard.
    focuses: Option<Place>,
    most: usize,
    /// The one that a link went to.
    found: Option<u64>,
    /// It still has to come in view, in so many frames.
    comes: Rc<Cell<u8>>,
    likers: Option<Likers>,
    pub ask_likers: Option<AskLikers>,
}

pub fn comments(thread: &Thread) -> impl Iterator<Item = &Shown> {
    std::iter::once(&thread.first).chain(&thread.replies)
}

/// How many people, places and so on.
pub fn counted(count: usize, one: &str, more: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { more })
}

impl Talks {
    pub fn new(
        my_name: SharedString,
        ask_likers: Option<AskLikers>,
        cx: &mut Context<PageView>,
    ) -> Talks {
        Talks {
            all: Vec::new(),
            texts: HashMap::new(),
            names: HashMap::new(),
            my_name,
            may_write: false,
            is_read: false,
            is_known: false,
            answered: HashSet::new(),
            in_text: Vec::new(),
            has_own: false,
            since: None,
            fields: Vec::new(),
            waiting: Vec::new(),
            open: None,
            marks: Rc::default(),
            card: cx.focus_handle(),
            panel: None,
            panel_button: cx.focus_handle(),
            card_scroll: ScrollHandle::new(),
            heard: SharedString::default(),
            card_at: Rc::default(),
            lost: Vec::new(),
            is_hidden: false,
            wants_place: false,
            focuses_thread: false,
            focuses: None,
            most: FEW,
            found: None,
            comes: Rc::default(),
            likers: None,
            ask_likers,
        }
    }

    /// Someone went on from the comment that a link went to.
    pub fn forget_found(&mut self) {
        self.found = None;
    }

    pub fn thread(&self, first: u64) -> Option<&Thread> {
        self.all.iter().find(|it| it.first.comment.id == first)
    }

    /// The thread that this comment is in.
    pub fn thread_of(&self, comment: u64) -> Option<&Thread> {
        self.all
            .iter()
            .find(|it| comments(it).any(|it| it.comment.id == comment))
    }

    pub fn field(&self, place: &Place, cx: &gpui_kit::App) -> Option<&Entity<CommentField>> {
        let mut all = self.fields.iter();
        all.find(|it| it.read(cx).place.is_same(place))
    }

    /// The words that someone is writing about.
    pub fn new_words(&self, cx: &gpui_kit::App) -> Option<&Entity<CommentField>> {
        let mut all = self.fields.iter();
        all.find(|it| matches!(it.read(cx).place, Place::Words(_)))
    }

    /// Whether someone else wrote it since this person looked here last. Without an earlier look
    /// nothing is, because then everything would be.
    pub fn is_unread(&self, it: &Comment, me: &str) -> bool {
        self.since.is_some_and(|since| it.at > since) && it.by.as_deref() != Some(me)
    }

    pub fn name_of(&self, it: &Comment, me: &str) -> SharedString {
        let by = it.by.as_deref();
        let known = by.and_then(|by| self.names.get(by)).cloned();
        known.unwrap_or_else(|| match by == Some(me) {
            true => self.my_name.clone(),
            false => "Someone".into(),
        })
    }
}

/// Whose comment it is, for a screen reader.
fn whose(name: &str, is_mine: bool) -> String {
    match is_mine {
        true => "your comment".into(),
        false => format!("the comment by {name}"),
    }
}

impl PageView {
    pub(super) fn asks_talks(&self, cx: &gpui_kit::App) -> Asks {
        let fields = self.talks.fields.iter();
        let fields = fields.filter_map(|it| it.read(cx).place.comment());
        let temporary = fields.chain(self.talks.open).chain(self.talks.found);
        let halves = self.halves.read(cx).temporary();
        let temporary = temporary.chain([self.id]).chain(halves);
        Asks {
            me: self.me.clone(),
            temporary: temporary.filter(|it| is_new(*it)).collect(),
            is_first: !self.talks.is_read,
        }
    }

    /// The page comes on the screen. Before this visit is stored.
    pub(super) fn talks_since(&mut self) {
        let id = self.id;
        let since = self.copy.read(|store| store.visited_at(id));
        self.talks.since = since.ok().flatten().flatten();
    }

    pub(super) fn take_talks(&mut self, known: Known, cx: &mut Context<Self>) {
        let talks = &mut self.talks;
        talks.is_read = true;
        talks.is_known = known.is_known;
        talks.names = known.names;
        talks.may_write = known.may_write;
        let real = |id: u64| known.real.get(&id).copied().unwrap_or(id);
        talks.open = talks.open.map(real);
        talks.found = talks.found.map(real);
        // Reading a text is work, so only for what is new.
        let mut old = std::mem::take(&mut talks.texts);
        for it in known.threads.iter().flat_map(comments) {
            let doc = &it.comment.doc;
            let text = old.remove(&it.comment.id).filter(|it| it.0 == *doc);
            let text = text.unwrap_or_else(|| (doc.clone(), adf::read(doc).into()));
            talks.texts.insert(it.comment.id, text);
        }
        talks.all = known.threads;
        let all = || talks.all.iter().flat_map(comments);
        talks.answered = all().filter_map(|it| it.comment.parent).collect();
        talks.has_own = all().any(|it| it.comment.by.as_deref() == Some(&self.me));
        let mut in_text: Vec<_> = talks
            .all
            .iter()
            .filter_map(|it| match &it.stand {
                Stand::Open(range) => Some((range.start, range.end, it.first.comment.id)),
                _ => None,
            })
            .collect();
        in_text.sort_unstable();
        talks.in_text = in_text.into_iter().map(|it| it.2).collect();
        let id = self.id;
        self.halves.update(cx, |halves, _| {
            halves.learn(&known.real);
            halves.read(id, known.half);
        });
        let here: Vec<u64> = talks
            .all
            .iter()
            .flat_map(comments)
            .map(|it| it.comment.id)
            .collect();
        for field in &talks.fields {
            field.update(cx, |field, cx| {
                if let Some(id) = field.place.comment() {
                    field.is_now_about(real(id));
                    field.is_gone = !here.contains(&real(id));
                    cx.notify();
                }
            });
        }
        self.talks_changed(cx);
    }

    /// Nothing of a page that someone may not see stays. What they were writing does.
    pub(super) fn clear_talks(&mut self, cx: &mut Context<Self>) {
        let talks = &mut self.talks;
        talks.all.clear();
        talks.in_text.clear();
        talks.is_known = false;
        talks.texts.clear();
        talks.names.clear();
        talks.likers = None;
        talks.may_write = false;
        self.talks_changed(cx);
    }

    /// With the fields that have to be there, and the keyboard in the one that someone asked for.
    pub(super) fn make_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.about.is_none() || !self.talks.is_read {
            return;
        }
        // Someone wrote, sent or threw it away where this page is open too.
        let halves = self.halves.clone();
        let is_old = |it: &Entity<CommentField>| {
            let it = it.read(cx);
            halves.read(cx).number(&it.key()) != it.seen
        };
        let count = self.talks.fields.len();
        self.talks.fields.retain(|it| !is_old(it));
        if self.talks.fields.len() != count {
            self.talks_changed(cx);
        }
        let mut waiting = std::mem::take(&mut self.talks.waiting);
        let has_new = |all: &[(Place, Value)]| all.iter().any(|it| it.0 == Place::New);
        for name in halves.read(cx).places(self.id) {
            let half = halves.read(cx).text(&(self.id, name.clone()));
            if let Some((place, text)) = half.and_then(|half| Place::read(&name, half))
                && self.talks.field(&place, cx).is_none()
            {
                waiting.retain(|it| !it.0.is_same(&place));
                waiting.push((place, text));
            }
        }
        if self.talks.may_write && self.talks.field(&Place::New, cx).is_none() && !has_new(&waiting)
        {
            waiting.push((Place::New, Value::Null));
        }
        for (place, text) in waiting {
            if self.talks.field(&place, cx).is_none() {
                let text = Some(text).filter(|it| !it.is_null());
                self.add_field(place, text, window, cx);
            }
        }
        // Whoever said something here chose it then.
        let is_first = self.talks.is_known && !self.talks.has_own;
        for field in &self.talks.fields {
            let is_new = field.read(cx).place.comment().is_none();
            field.update(cx, |field, _| field.offer_watch(is_first && is_new));
        }
        if let Some(place) = self.talks.focuses.take()
            && let Some(field) = self.talks.field(&place, cx)
        {
            let focus = field.read(cx).focus(cx);
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
    }

    fn add_field(
        &mut self,
        place: Place,
        text: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_on_words = matches!(place, Place::Words(_));
        let field = cx.new(|cx| CommentField::new(self, place, text.as_ref(), window, cx));
        cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                FieldEvent::Save => this.send_field(field, window, cx),
                FieldEvent::Left { is_done } => this.left_field(field, *is_done, window, cx),
            },
        )
        .detach();
        if is_on_words {
            // Their colour says it from now on.
            TextSelection::clear(window, cx);
        }
        self.talks.fields.push(field);
        self.talks_changed(cx);
    }

    /// Opens the field at this place. What someone wrote there before is still in it.
    pub(super) fn write_at(&mut self, place: Place, cx: &mut Context<Self>) {
        self.talks.forget_found();
        if self.talks.field(&place, cx).is_none() {
            let text = match &place {
                Place::Edit(_, from) => from.clone(),
                _ => Value::Null,
            };
            self.talks.waiting.push((place.clone(), text));
        }
        self.talks.focuses = Some(place);
        cx.notify();
    }

    fn remove_field(&mut self, field: &Entity<CommentField>, cx: &mut Context<Self>) {
        self.talks.fields.retain(|it| it != field);
        self.talks_changed(cx);
    }

    fn left_field(
        &mut self,
        field: &Entity<CommentField>,
        is_done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = field.read(cx).place.clone();
        self.focus_after(&place, window, cx);
        if is_done && place != Place::New {
            self.remove_field(field, cx);
        }
        cx.notify();
    }

    /// Where the keyboard goes once a field is gone.
    fn focus_after(&self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match place {
            Place::New => self.focus(cx),
            Place::Words(_) => {
                let panel = self.talks.panel.as_ref();
                panel.map_or_else(|| self.focus(cx), |it| it.focus.clone())
            }
            Place::Answer(id) | Place::Edit(id, _) => self.focus_of_thread(*id, cx),
        };
        focus.focus(window, cx);
    }

    /// What has the thread of this comment: the panel, the card beside the text, or the page.
    pub(super) fn focus_of_thread(&self, comment: u64, cx: &gpui_kit::App) -> FocusHandle {
        let thread = self.talks.thread_of(comment);
        let is_on_words = thread.is_some_and(|it| it.stand != Stand::Footer);
        match &self.talks.panel {
            Some(panel) if is_on_words => panel.focus.clone(),
            None if is_on_words && self.talks.open.is_some() => self.talks.card.clone(),
            _ => self.focus(cx),
        }
    }

    /// Changes the copy and sends it. `then` is for when that worked, once the page shows it.
    fn change_talks<T: Send + 'static>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<Result<T, NotNow>, StoreError> + Send + 'static,
        then: impl FnOnce(&mut PageView, T, &mut Window, &mut Context<PageView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (changing, shell, id) = (self.copy.write(act, cx), self.shell.clone(), self.id);
        cx.spawn_in(window, async move |this, cx| {
            let done = changing.await;
            // Also when the page is gone from the screen by now.
            let _ = shell.update(cx, |shell, cx| {
                shell.send_wiki_edits(cx);
                shell.read_page_again(id, cx);
            });
            let _ = this.update_in(cx, |this, window, cx| match done {
                Some(Ok(Ok(done))) => then(this, done, window, cx),
                Some(Ok(Err(why))) => this.say(why.to_string(), cx),
                _ => this.say(NOT_NOW, cx),
            });
        })
        .detach();
    }

    fn send_field(
        &mut self,
        field: &Entity<CommentField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let it = field.read(cx);
        let Some(doc) = it.body(cx).filter(|_| !it.is_busy(cx)) else {
            return;
        };
        let place = it.place.clone();
        if let Place::Edit(id, from) = &place {
            let now = self.talks.texts.get(id).map(|it| it.0.clone());
            if !it.is_changed(cx) {
                return field.update(cx, |_, cx| cx.emit(FieldEvent::Left { is_done: true }));
            }
            // Nobody may lose what they wrote in the browser meanwhile.
            if let Some(now) = now.filter(|it| !adf::same(it, from)) {
                return field.update(cx, |field, cx| {
                    field.place = Place::Edit(*id, now);
                    field.keep(cx);
                    field.problem = Some(
                        "This comment changed since you started. Save again to go over that."
                            .into(),
                    );
                    cx.notify();
                });
            }
        }
        self.send(field, doc, false, window, cx);
    }

    /// `is_below` is for one on words that goes below the page after all.
    fn send(
        &mut self,
        field: &Entity<CommentField>,
        doc: Value,
        is_below: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        /// How it went.
        enum Sent {
            Yes(Option<u64>),
            No(String),
        }
        let it = field.read(cx);
        let (place, watches) = (it.place.clone(), it.watches);
        let (key, number) = (it.key(), it.seen);
        let (page, me, now) = (self.id, self.me.clone(), Utc::now());
        let to = place.clone();
        let (place_name, sent) = (key.1.clone(), doc.clone());
        let written = self.halves.update(cx, |halves, cx| halves.start(&key, cx));
        let act = move |store: &mut Store| {
            let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
            store.sending(&place_name);
            let done = match &to {
                _ if is_below => store.add_comment(page, &doc, None, now)?.map(Some),
                Place::New => store.add_comment(page, &doc, None, now)?.map(Some),
                Place::Words(words) => {
                    let text = store.shown(page)?;
                    let range = text.as_ref().and_then(|it| words.letters(&it.doc));
                    match text.zip(range) {
                        Some((text, range)) => {
                            let on = Some((&text.doc, range));
                            store.add_comment(page, &doc, on, now)?.map(Some)
                        }
                        None => return Ok(Sent::No(WORDS_GONE.into())),
                    }
                }
                Place::Answer(id) => store.reply(*id, &doc, now)?.map(Some),
                Place::Edit(id, _) => store.edit_comment(*id, &doc, &me, now)?.map(|()| None),
            };
            let id = match done {
                Ok(id) => id,
                Err(why) => return Ok(Sent::No(why.to_string())),
            };
            *written = number;
            if watches == Some(true) {
                // Without it the comment still goes.
                let _ = store.watch(&Watched::Content(page), true, now);
            }
            Ok(Sent::Yes(id))
        };
        let halves = self.halves.clone();
        let field = field.downgrade();
        let (changing, shell) = (self.copy.write(act, cx), self.shell.clone());
        cx.spawn_in(window, async move |this, cx| {
            let done = changing.await;
            // Also when the page is gone from the screen by now.
            let sent_one = matches!(done, Some(Ok(Sent::Yes(_)))).then_some(number);
            let is_all = halves.update(cx, |halves, cx| halves.finish(&key, sent_one, cx));
            if let Some(Ok(Sent::Yes(id))) = &done
                && let Some(id) = *id
                && matches!(place, Place::Words(_))
                && !is_below
            {
                // Before the page reads it, so its words keep the colour of an open one.
                let _ = this.update(cx, |this, _| this.talks.open = Some(id));
            }
            let _ = shell.update(cx, |shell, cx| {
                shell.send_wiki_edits(cx);
                shell.read_page_again(page, cx);
            });
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(field) = field.upgrade() else { return };
                let problem = match &done {
                    Some(Ok(Sent::Yes(_))) => None,
                    Some(Ok(Sent::No(why))) => Some(why.clone()),
                    _ => Some(NOT_NOW.into()),
                };
                if let Some(problem) = problem {
                    return field.update(cx, |field, cx| {
                        field.problem = Some(problem.into());
                        cx.notify();
                    });
                }
                this.say_heard("Added what you wrote", cx);
                if !is_all {
                    return field.update(cx, |field, cx| {
                        if let Place::Edit(id, _) = field.place {
                            field.place = Place::Edit(id, sent);
                        }
                        field.keep(cx);
                        let is_edit = matches!(field.place, Place::Edit(..));
                        field.problem = Some(match is_edit {
                            true => "What you typed after saving isn't in the comment yet.".into(),
                            false => TYPED_ON.into(),
                        });
                        cx.notify();
                    });
                }
                field.update(cx, |field, cx| field.empty(cx));
                match &place {
                    Place::Words(_) if is_below => {
                        this.remove_field(&field, cx);
                        this.focus(cx).focus(window, cx);
                        if let Some(Ok(Sent::Yes(Some(id)))) = done {
                            this.go_to_comment(id, cx);
                        }
                    }
                    Place::New => this.focus_after(&place, window, cx),
                    Place::Words(_) => {
                        this.remove_field(&field, cx);
                        let id = this.talks.open.unwrap_or_default();
                        this.focus_of_thread(id, cx).focus(window, cx);
                    }
                    _ => {
                        this.focus_after(&place, window, cx);
                        this.remove_field(&field, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts a comment whose words went away below the page, with those words above it.
    fn put_words_below(
        &mut self,
        field: &Entity<CommentField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let it = field.read(cx);
        let (Place::Words(words), Some(mut doc)) = (&it.place, it.body(cx)) else {
            return;
        };
        if it.is_busy(cx) {
            return;
        }
        let quote = json!({"type": "blockquote", "content": [{"type": "paragraph",
            "content": [{"type": "text", "text": words.words}]}]});
        if let Some(all) = doc["content"].as_array_mut() {
            all.insert(0, quote);
        }
        self.send(field, doc, true, window, cx);
    }

    /// For a screen reader. The number makes it other words than the last time.
    fn say_heard(&mut self, what: &str, cx: &mut Context<Self>) {
        let count = self.talks.all.iter().flat_map(comments).count();
        let count = counted(count, "comment", "comments");
        self.talks.heard = format!("{what}. {count}").into();
        cx.notify();
    }

    pub(super) fn resolve(
        &mut self,
        comment: u64,
        to: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.id;
        // Its button can go away.
        self.focus_of_thread(comment, cx).focus(window, cx);
        self.change_talks(
            move |store| store.resolve(comment, to, Utc::now()),
            move |this, (), window, cx| {
                if to {
                    this.left_page(window, cx);
                }
                let copy = this.copy.clone();
                let undo = move |_: &mut crate::shell::Shell, cx: &mut Context<_>| {
                    let copy = copy.clone();
                    let act = move |store: &mut Store| store.resolve(comment, !to, Utc::now());
                    let changing = copy.write(act, cx);
                    cx.spawn(async move |shell, cx| {
                        let done = changing.await;
                        let _ = shell.update(cx, |shell: &mut crate::shell::Shell, cx| {
                            match done {
                                Some(Ok(Ok(()))) => {}
                                Some(Ok(Err(why))) => shell.say(why.to_string(), cx),
                                _ => shell.say(NOT_NOW.into(), cx),
                            }
                            shell.send_wiki_edits(cx);
                            shell.read_page_again(page, cx);
                        });
                    })
                    .detach();
                };
                let said = match to {
                    true => "Resolved the comment",
                    false => "Reopened the comment",
                };
                this.shell_later(
                    move |shell, cx| {
                        let key = (TO_UNDO, comment);
                        shell.say_with_undo_for(key, "undo-resolve", said.into(), undo, cx);
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn like_comment(
        &mut self,
        comment: u64,
        to: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = move |store: &mut Store| store.like_comment(comment, to, Utc::now());
        self.change_talks(act, |_, (), _, _| (), window, cx);
    }

    fn like_page(&mut self, to: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let act = move |store: &mut Store| store.like(id, to, Utc::now());
        self.change_talks(act, |_, _, _, _| (), window, cx);
    }

    fn ask_delete(&mut self, comment: u64, window: &mut Window, cx: &mut Context<Self>) {
        let me = self.me.clone();
        let may = self
            .copy
            .read(|store| store.may_delete_comment(comment, &me));
        match may {
            Ok(Some(Ok(()))) => {}
            Ok(Some(Err(why))) => return self.say(why.to_string(), cx),
            _ => return self.say(NOT_NOW, cx),
        }
        let has_replies = self.has_replies(comment);
        let this = cx.weak_entity();
        let act = move |window: &mut Window, cx: &mut gpui_kit::App| {
            let me = me.clone();
            let _ = this.update(cx, |this, cx| {
                // Its button goes away.
                this.focus_of_thread(comment, cx).focus(window, cx);
                let act = move |store: &mut Store| store.delete_comment(comment, &me, Utc::now());
                let then =
                    move |this: &mut PageView, (), window: &mut Window, cx: &mut Context<_>| {
                        this.left_page(window, cx);
                        this.say_heard("Deleted the comment", cx);
                    };
                this.change_talks(act, then, window, cx);
            });
        };
        let title = match has_replies {
            true => "Delete this comment? Its replies stay.",
            false => "Delete this comment?",
        };
        confirm(title, ("Delete", "Cancel"), act, window, cx);
    }

    fn has_replies(&self, comment: u64) -> bool {
        self.talks.answered.contains(&comment)
    }

    fn copy_comment_link(&mut self, comment: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.link_to_comment(comment) else {
            return;
        };
        self.with_shell(
            move |shell, _, cx| {
                shell.copy_text(url, "Copied the link to the comment".into(), cx);
            },
            window,
            cx,
        );
    }

    fn link_to_comment(&self, comment: u64) -> Option<String> {
        let about = self.about.as_ref()?;
        let site: &SiteUrl = &self.site;
        let space = about.space.as_ref()?;
        let url = link_to(site, &space.key, &about.content, None, Some(comment))?;
        (!is_new(comment)).then(|| url.into())
    }

    /// Someone comes here by a link to a comment. `false` when it isn't here.
    pub(super) fn go_to_comment(&mut self, comment: u64, cx: &mut Context<Self>) -> bool {
        let Some(thread) = self.talks.thread_of(comment) else {
            return false;
        };
        let (first, is_footer) = (thread.first.comment.id, thread.stand == Stand::Footer);
        self.talks.found = Some(comment);
        if is_footer {
            let below = self.footer().position(|it| it.first.comment.id == first);
            self.talks.most = self.talks.most.max(below.unwrap_or(0) + 1);
            self.talks.comes.set(MOST_FRAMES);
            self.reader.read(cx).list().scroll_to_end();
        } else {
            self.open_thread(first, true, cx);
        }
        cx.notify();
        true
    }

    /// Those about the whole page, the newest first.
    pub fn footer(&self) -> impl Iterator<Item = &Thread> {
        let all = self.talks.all.iter().rev();
        all.filter(|it| it.stand == Stand::Footer)
    }

    fn ask_likers(&mut self, of: u64, cx: &mut Context<Self>) {
        let ask = self.talks.ask_likers.clone();
        let asking = cx.background_spawn(async move { ask.ok_or(Asked::Offline)?(of) });
        self.talks.likers = Some(Likers {
            of,
            names: None,
            _asking: cx.spawn(async move |this, cx| {
                let names = asking.await;
                let _ = this.update(cx, |this: &mut PageView, cx| {
                    if let Some(likers) = &mut this.talks.likers {
                        likers.names = Some(names);
                    }
                    cx.notify();
                });
            }),
        });
        cx.notify();
    }

    /// The button to like something, and the number that tells who do. `of` is `None` for what
    /// Confluence doesn't have yet.
    fn like_buttons(
        &self,
        (place, id): (&'static str, u64),
        what: &str,
        (count, liked): (u64, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_page = id == self.id;
        let muted = cx.roles().text_muted;
        let like = Button::new(SharedString::from(format!("{place}-like-{id}")));
        let like = ui::chosen(like.ghost().xsmall(), liked, cx)
            .icon(IconName::ThumbsUp)
            .label(if liked { "Liked" } else { "Like" })
            .toggled(liked)
            .accessibility_label(format!("Like {what}"))
            .when(!liked, |it| it.text_color(muted))
            .on_click(cx.listener(move |page, _, window, cx| match is_page {
                true => page.like_page(!liked, window, cx),
                false => page.like_comment(id, !liked, window, cx),
            }));
        let who = (count > 0).then(|| {
            let likers = self.talks.likers.as_ref().filter(|it| it.of == id);
            let trigger = Button::new(SharedString::from(format!("{place}-likes-{id}")))
                .ghost()
                .xsmall()
                .label(count.to_string())
                .text_color(muted)
                .tooltip("Who likes this")
                .accessibility_label(format!(
                    "{} {what}, see who",
                    counted(count as usize, "person likes", "people like")
                ));
            let lines = match likers.map(|it| &it.names) {
                None => Vec::new(),
                Some(None) => vec!["Asking Confluence…".into()],
                Some(Some(Err(why))) => vec![format!("Jirst can't get the names now. {why}")],
                Some(Some(Ok(names))) => self.likers(names, liked, count),
            };
            let is_list = matches!(likers, Some(it) if matches!(it.names, Some(Ok(_))));
            Popover::new(SharedString::from(format!("{place}-who-likes-{id}")))
                .open(likers.is_some())
                .on_open_change(cx.listener(move |page, open: &bool, _, cx| match open {
                    true => page.ask_likers(id, cx),
                    false => {
                        page.talks.likers = None;
                        cx.notify();
                    }
                }))
                .trigger(trigger)
                .content(move |_, _, _| {
                    let lines = lines.iter().enumerate().map(|(at, it)| {
                        let it = SharedString::from(it.clone());
                        let role = if is_list {
                            Role::ListItem
                        } else {
                            Role::Status
                        };
                        div()
                            .id(("liker", at))
                            .role(role)
                            .aria_label(it.clone())
                            .test_support()
                            .child(it)
                    });
                    v_flex()
                        .id("likers")
                        .test_support()
                        .when(is_list, |it| {
                            it.role(Role::List).aria_label("Who likes this")
                        })
                        .max_w(px(260.))
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .gap_1()
                        .text_sm()
                        .children(lines)
                })
        });
        h_flex().child(like).children(who).into_any_element()
    }

    /// With what this person just did, which Confluence may not know yet.
    fn likers(&self, all: &Likes, liked: bool, count: u64) -> Vec<String> {
        let others = all.iter().filter(|it| it.0 != self.me);
        let mut names: Vec<_> = others.map(|it| it.1.clone()).collect();
        if liked {
            names.insert(0, self.talks.my_name.to_string());
        }
        // Confluence doesn't always name all of them.
        let more = (count as usize).saturating_sub(names.len());
        if more > 0 {
            names.push(format!(
                "and {}",
                counted(more, "other person", "other people")
            ));
        }
        names
    }

    /// One comment with what someone can do with it.
    pub(super) fn comment(
        &self,
        place: &'static str,
        thread: &Thread,
        it: &Shown,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let comment = &it.comment;
        let id = comment.id;
        let (roles, now) = (cx.roles(), Utc::now());
        let is_mine = comment.by.as_deref() == Some(&self.me);
        let is_reply = id != thread.first.comment.id;
        let author = self.talks.name_of(comment, &self.me);
        let content = self.about.as_ref().map(|it| &it.content);
        let is_author = content.is_some_and(|it| {
            it.kind == Kind::Blog && it.made_by.is_some() && it.made_by == comment.by
        });
        let is_unread = self.talks.is_unread(comment, &self.me);
        let edited = (comment.version.number > 1).then(|| {
            let whole = format!("Edited {}", time_text(comment.version.at));
            div()
                .id("edited")
                .aria_label("Edited")
                .test_support()
                .child("Edited")
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        });
        let corner = cx.theme().radius_tokens().sm;
        let mark = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .role(Role::Label)
                .aria_label(text)
                .test_support()
                .flex_shrink_0()
                .px_1()
                .rounded(corner)
                .child(text)
        };
        let is_going = |it: &&WikiEdit| matches!(it.state, WikiState::Waiting | WikiState::Sending);
        // A like goes by itself, and nobody waits for it.
        let waits = it
            .edits
            .iter()
            .any(|it| is_going(&it) && it.step != "like comment");
        let waits = waits.then_some(match &self.trouble {
            Some(Trouble::Asked(Asked::Offline)) => "Waiting for a connection",
            _ => "Sending…",
        });
        let stopped = it.edits.iter().find(|it| !is_going(it));
        let stopped = stopped.map(|edit| self.stopped(place, it, edit, cx));
        let edit = self
            .talks
            .fields
            .iter()
            .find(|it| matches!(it.read(cx).place, Place::Edit(about, _) if about == id));
        let reply = self.talks.field(&Place::Answer(id), cx);
        let text = self.talks.texts.get(&id).map(|it| it.1.clone());
        let text = text.map(|text| {
            let id = SharedString::from(format!("{place}-comment-{id}-text"));
            RichText::new(id, text, self.around.clone())
        });
        let name = format!("Comment by {author}");
        let is_found = self.talks.found == Some(id);
        let mut label = name;
        for (is_so, word) in [(is_unread, ", new"), (is_found, ", the link goes here")] {
            label += if is_so { word } else { "" };
        }
        let (comes, list) = (
            self.talks.comes.clone(),
            self.reader.read(cx).list().clone(),
        );
        let comes = (is_found && place == BELOW).then_some((comes, list));
        let acts = edit
            .is_none()
            .then(|| self.acts(place, thread, it, &author, is_mine, cx));
        h_flex()
            .id(SharedString::from(format!("{place}-comment-{id}")))
            .role(Role::Article)
            .aria_label(label)
            .test_support()
            .when(is_reply, |it| it.ml(REPLY))
            .items_start()
            .gap_2()
            .when(is_found, |it| {
                let line = div().absolute().left(px(-8.)).top_0().bottom_0().w(px(2.));
                it.relative()
                    .rounded(cx.theme().radius)
                    .bg(roles.selected)
                    .child(line.bg(roles.accent_text))
            })
            .when_some(comes, |it, (comes, list)| {
                it.on_prepaint(move |bounds, window, _| {
                    let left = comes.get();
                    if left == 0 {
                        return;
                    }
                    comes.set(left - 1);
                    let away = bounds.top() - window.content_mask().bounds.top() - px(8.);
                    let list = list.clone();
                    // The list is busy with this frame.
                    window.on_next_frame(move |window, _| {
                        if away.abs() > px(1.) {
                            list.scroll_by(away);
                        }
                        window.refresh();
                    });
                })
            })
            .child(div().flex_shrink_0().child(named(
                SharedString::from(format!("{place}-picture-{id}")),
                comment.by.as_deref(),
                &author,
                Tab::Not,
                person(Some(author.clone()), cx).of(comment.by.clone()),
                cx,
            )))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .min_h_6()
                            .flex_wrap()
                            .gap_x_2()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(px(280.))
                                    .text_sm()
                                    .text_color(roles.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(named(
                                        SharedString::from(format!("{place}-author-{id}")),
                                        comment.by.as_deref(),
                                        &author,
                                        Tab::Stop,
                                        // The card has the whole name.
                                        div().truncate().child(author.clone()),
                                        cx,
                                    )),
                            )
                            .children(is_author.then(|| {
                                mark("is-author", "Author")
                                    .bg(roles.sunken)
                                    .text_color(roles.text)
                            }))
                            .child(time(comment.at, now))
                            .children(edited)
                            .children(is_unread.then(|| {
                                mark("is-new", "New")
                                    .bg(roles.info_tint)
                                    .text_color(roles.info)
                            }))
                            .children(waits),
                    )
                    .map(|it| match edit {
                        Some(field) => it.child(field.clone()),
                        None => it.children(text),
                    })
                    .children(stopped)
                    .children(acts)
                    .children(reply.map(|it| div().pt_1().child(it.clone()))),
            )
            .into_any_element()
    }

    fn acts(
        &self,
        place: &'static str,
        thread: &Thread,
        it: &Shown,
        author: &str,
        is_mine: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = it.comment.id;
        let first = thread.first.comment.id;
        let muted = cx.roles().text_muted;
        let whose = whose(author, is_mine);
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{place}-{key}-{id}")))
                .ghost()
                .xsmall()
                .label(text)
                .accessibility_label(format!("{text} {whose}"))
                .text_color(muted)
        };
        let may_write = self.talks.may_write;
        let reply = may_write.then(|| {
            button("reply", "Reply")
                .accessibility_label(format!("Reply to {whose}"))
                .on_click(cx.listener(move |page, _, _, cx| {
                    if page
                        .talks
                        .thread(first)
                        .is_some_and(|it| it.stand != Stand::Footer)
                    {
                        page.open_thread(first, false, cx);
                    }
                    page.write_at(Place::Answer(id), cx);
                }))
        });
        let from = it.comment.doc.clone();
        let edit = (is_mine && may_write).then(|| {
            button("edit", "Edit").on_click(cx.listener(move |page, _, _, cx| {
                page.write_at(Place::Edit(id, from.clone()), cx);
            }))
        });
        // Confluence only deletes one with replies for an administrator of the space.
        let space = self.about.as_ref().and_then(|it| it.space.as_ref());
        let is_administrator = space
            .and_then(|it| it.operations.as_ref())
            .is_some_and(|it| it.iter().any(|it| it == "administer"));
        let may_delete = is_administrator || is_mine && !self.has_replies(id);
        let delete = may_delete.then(|| {
            button("delete", "Delete").on_click(cx.listener(move |page, _, window, cx| {
                page.ask_delete(id, window, cx);
            }))
        });
        let link = self.link_to_comment(id).map(|_| {
            Button::new(SharedString::from(format!("{place}-link-{id}")))
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Link).text_color(muted))
                .tooltip("Copy link to comment")
                .accessibility_label(format!("Copy link to {whose}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.copy_comment_link(id, window, cx);
                }))
        });
        let likes = it.comment.likes.unwrap_or(0);
        let liked = it.comment.liked == Some(true);
        h_flex()
            // The text of the first button lines up with the comment.
            .mx(px(-4.))
            .flex_wrap()
            .gap_1()
            .child(self.like_buttons((place, id), &whose, (likes, liked), cx))
            .children(reply)
            .children(edit)
            .children(delete)
            .children(link)
            .into_any_element()
    }

    /// Why something about a comment doesn't go, and what someone can do about it.
    fn stopped(
        &self,
        place: &'static str,
        shown: &Shown,
        edit: &WikiEdit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, comment) = (edit.id, shown.comment.id);
        let is_making = edit.step == "comment";
        let what = match &*edit.step {
            "comment" => "Your comment isn't in Confluence",
            "edit comment" => "Your change isn't in Confluence",
            "resolve" => "Confluence didn't resolve or reopen this",
            "like comment" => "Confluence didn't take your like",
            "delete comment" => "This comment isn't deleted",
            _ => "A file in this comment isn't in Confluence",
        };
        let is_gone = edit.state == WikiState::Refused(Why::WordsGone);
        let why = match &edit.state {
            WikiState::Conflict => {
                "This comment changed somewhere else meanwhile. What you see is what Confluence has."
                    .into()
            }
            WikiState::Refused(Why::WordsGone) => {
                "The words that it is about aren't on the page any more.".into()
            }
            WikiState::Refused(why) => format!("{why}."),
            _ => "Jirst doesn't know whether it arrived.".into(),
        };
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{place}-{key}-{id}")))
                .xsmall()
                .label(text)
                .accessibility_label(format!("{text}: {what}"))
        };
        let again = match (&edit.state, is_gone) {
            (_, true) => button("put-below", "Put it below the page").on_click(cx.listener(
                move |page, _, window, cx| {
                    let act = move |store: &mut Store| store.put_below(id);
                    page.change_talks(act, |_, (), _, _| (), window, cx);
                },
            )),
            (WikiState::Conflict, _) => button("use-mine", "Use mine")
                .on_click(cx.listener(move |page, _, window, cx| page.retry_edit(id, window, cx))),
            _ => button("try-again", "Try again")
                .on_click(cx.listener(move |page, _, window, cx| page.retry_edit(id, window, cx))),
        };
        let words = edit.data.get("doc").map(as_plain);
        let copy = words.map(|words| {
            button("copy-text", "Copy text").on_click(cx.listener(move |page, _, window, cx| {
                let words = words.clone();
                page.with_shell(
                    move |shell, _, cx| shell.copy_text(words, "Copied the text".into(), cx),
                    window,
                    cx,
                );
            }))
        });
        let has_text = is_making || edit.step == "edit comment";
        let discard =
            button("discard", "Discard").on_click(cx.listener(move |page, _, window, cx| {
                let (me, this) = (page.me.clone(), cx.weak_entity());
                let act = move |window: &mut Window, cx: &mut gpui_kit::App| {
                    let me = me.clone();
                    let act = move |store: &mut Store| match is_making {
                        // With what still waits behind it.
                        true => store.delete_comment(comment, &me, Utc::now()),
                        false => store.drop_edit(id),
                    };
                    let _ = this.update(cx, |page, cx| {
                        page.focus_of_thread(comment, cx).focus(window, cx);
                        page.change_talks(act, |_, (), _, _| (), window, cx);
                    });
                };
                match has_text {
                    true => confirm(
                        "Discard what you wrote?",
                        ("Discard", "Keep it"),
                        act,
                        window,
                        cx,
                    ),
                    false => act(window, cx),
                }
            }));
        let text = SharedString::from(format!("{what}. {why}"));
        v_flex()
            .id(SharedString::from(format!("{place}-stopped-{id}")))
            .test_support()
            .py_1()
            .gap_1()
            .child(ui::problem(text, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(again)
                    .children(copy)
                    .child(discard),
            )
            .into_any_element()
    }

    fn retry_edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let act = move |store: &mut Store| store.retry(id).map(Ok);
        self.change_talks(act, |_, (), _, _| (), window, cx);
    }

    /// What someone wrote for a comment that isn't there any more. Nobody may lose that.
    pub(super) fn orphans(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let fields = self.talks.fields.iter();
        let gone = fields.filter(|it| it.read(cx).is_gone).cloned();
        let gone: Vec<_> = gone.collect();
        gone.into_iter().map(|it| self.with_copy(&it, cx)).collect()
    }

    /// A field whose text can't go where it was meant for, with a way to keep it.
    fn with_copy(&self, field: &Entity<CommentField>, cx: &mut Context<Self>) -> AnyElement {
        let from = field.clone();
        let copy = Button::new(("copy-half", field.entity_id()))
            .small()
            .label("Copy text")
            .on_click(cx.listener(move |page, _, window, cx| {
                let Some(doc) = from.read(cx).body(cx) else {
                    return;
                };
                page.with_shell(
                    move |shell, _, cx| {
                        shell.copy_text(as_plain(&doc), "Copied the text".into(), cx);
                    },
                    window,
                    cx,
                );
            }));
        v_flex()
            .gap_2()
            .items_start()
            .child(field.clone())
            .child(copy)
            .into_any_element()
    }

    /// The field for a comment on words, which can have lost those.
    pub(super) fn words_field(
        &self,
        field: &Entity<CommentField>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if field.read(cx).problem.as_deref() != Some(WORDS_GONE) {
            return field.clone().into_any_element();
        }
        let from = field.clone();
        let below = Button::new("put-words-below")
            .small()
            .label("Put it below the page")
            .disabled(field.read(cx).is_busy(cx))
            .on_click(cx.listener(move |page, _, window, cx| {
                page.put_words_below(&from, window, cx);
            }));
        v_flex()
            .gap_2()
            .items_start()
            .child(field.clone())
            .child(below)
            .into_any_element()
    }
}

const WORDS_GONE: &str = "These words aren't on the page any more.";
const TYPED_ON: &str = "Your comment went without what you typed after that. Save makes another comment, with all of this.";
const BELOW: &str = "below";
pub const NOT_HERE: &str = "Jirst doesn't have the comments of this page yet";

/// Below the text: whether someone likes the page.
pub fn like(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let content = &page.about.as_ref()?.content;
    let extras = content.extras.as_ref()?;
    let is_there = matches!(content.kind, Kind::Page | Kind::Blog)
        && content.status == Life::Current
        && !is_new(page.id);
    is_there.then(|| {
        let likes = (extras.likes, extras.liked == Some(true));
        let what = page.kind().to_lowercase();
        let row = page.like_buttons(("page", page.id), &format!("this {what}"), likes, cx);
        h_flex().mx(px(-4.)).pb_6().child(row).into_any_element()
    })
}

/// The comments about the whole page, below its text.
pub fn below(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let content = &page.about.as_ref()?.content;
    if !matches!(content.kind, Kind::Page | Kind::Blog) || !page.has_loaded() {
        return None;
    }
    let count = page.footer().map(|it| comments(it).count()).sum::<usize>();
    let orphans = page.orphans(cx);
    let field = page.talks.field(&Place::New, cx).cloned();
    let field = field.filter(|it| page.talks.may_write || it.read(cx).is_changed(cx));
    if count == 0 && field.is_none() && orphans.is_empty() && content.status != Life::Current {
        return None;
    }
    let note = (!page.talks.may_write && content.status == Life::Current).then(|| {
        let text = "Confluence doesn't allow you to comment here";
        div()
            .id("no-comments")
            .role(Role::Note)
            .aria_label(text)
            .test_support()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(text)
    });
    let all: Vec<&Thread> = page.footer().collect();
    let left = all.len().saturating_sub(page.talks.most);
    let threads: Vec<_> = all
        .iter()
        .take(page.talks.most)
        .map(|thread| {
            let lines: Vec<_> = comments(thread)
                .map(|it| page.comment(BELOW, thread, it, cx))
                .collect();
            v_flex().gap_3().children(lines)
        })
        .collect();
    let more = (left > 0).then(|| {
        Button::new("older-comments")
            .small()
            .label(format!(
                "Show {}",
                counted(left.min(FEW), "older comment", "older comments")
            ))
            .on_click(cx.listener(|page, _, _, cx| {
                page.talks.most += FEW;
                cx.notify();
            }))
    });
    let unknown = (!page.talks.is_known).then(|| {
        let text = match page.talks.all.is_empty() {
            true => NOT_HERE,
            false => "There can be more comments. Jirst doesn't have all of this page yet",
        };
        let line = div().id("comments-not-here").role(Role::Note);
        let line = line.aria_label(text).test_support().text_sm();
        line.text_color(cx.roles().text_muted).child(text)
    });
    let title = match count {
        0 => "Comments".to_string(),
        _ => counted(count, "comment", "comments"),
    };
    let list = v_flex()
        .id("comments")
        .role(Role::Group)
        .aria_label(match page.talks.is_known {
            true => format!("Comments below the page, {count}"),
            false => "Comments below the page".into(),
        })
        .test_support()
        .pt_6()
        .pb_12()
        .gap_4()
        .border_t_1()
        .border_color(cx.roles().line)
        .child(
            div()
                .id("comments-title")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(title.clone())
                .test_support()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(note)
        .children(unknown)
        .children(field)
        .children(orphans)
        .children(threads)
        .children(more.map(|it| h_flex().child(it)));
    Some(list.into_any_element())
}
