//! Editing a page: its title and text as fields, the draft that is always stored, and publishing.
//!
//! The editor is the top layer of the page in the copy, see [`jirst_core::wiki::editing`]. Everything
//! that writes there goes through [`EditPage::write`], so an older text never takes the place of a
//! newer one.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, AnyWeakEntity, App, AsyncWindowContext, Context, Entity, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, Pixels, Render, Role, SharedString, Subscription, Task, WeakEntity,
    Window, actions,
    assets::IconName,
    base::TestSupportExt,
    component::{ElementExt, WindowExt, h_flex, v_flex},
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    adf,
    api::ApiError,
    editor::{Act, Snapshot, Spot as TextSpot},
    edits::Person,
    store::StoreError,
    wiki::{
        Kind, Layer, Store, Text, WikiCommand, WikiEvent,
        editing::{CantEdit, Opened, Stored, Writing},
        edits::{DraftPlace, Left, MakeAs, NotNow, Spot, Thrown, title_taken_text},
        links::{by_title, change_links},
        live::Goes,
        macros::forms::Settings,
        merge::Merge,
    },
};
use serde_json::Value;

use super::{
    actions::plainly,
    ask,
    comparison::{Comparison, Named},
    copy::{StoreLate, WikiCopy},
    edit_bar, edit_media, first_publish,
    keys::Keys,
    links,
    macro_form::{self, Applied, Closed, MacroForm, OnPage},
    page::{PageView, Where},
    search_filters::FromCopy,
    side::Side,
    template_edit::TemplateEdit,
    templates::{self, Fill, Said, Templates},
};
use crate::{
    edit::comment::confirm,
    editor::{
        self, Command, Do, Mentionable, RichText as TextEditor, RichTextEvent,
        macros::{Came, name_of},
        place::{Bring, first_in_view},
    },
    palette,
    panel::rich_text::{Reader, RichText},
    shell::Shell,
    shortcuts::{self, Group, Place, Shortcut},
    theme::ActiveRoles,
};

/// At most this much of what someone typed is gone when Jirst stops.
const REST: Duration = Duration::from_secs(1);
/// Looks again whether someone is done with a dialog.
const SOON: Duration = Duration::from_millis(100);
/// After it didn't work.
const AGAIN: Duration = Duration::from_secs(5);
const LATE: &str = "Jirst can't store what you typed last. Edit the page to try it again";
/// How often a closed editor tries to store its last letters.
const MOST_TRIES: usize = 20;
/// Someone who types a title sees that it is taken this long after the last letter.
const LOOKS_AFTER: Duration = Duration::from_millis(400);
/// Throwing away more work than this asks first.
const MUCH_WORK: Duration = Duration::from_secs(60);
/// Confluence takes no more.
const LONGEST_TITLE: usize = 255;
const ONLY_READ: &str = "Only read a live doc, or edit it again";
pub const NOT_NOW: &str = "Jirst can't change its copy now. Try it again";
/// How long someone can take back that they threw their changes away.
pub const TO_UNDO: Duration = Duration::from_secs(10);

/// The same for a change to so many. Confluence does about one per second, and as long as it goes on
/// someone can see that it was the wrong list.
pub fn to_undo(count: usize) -> Duration {
    match count {
        0 | 1 => TO_UNDO,
        _ => TO_UNDO * 2 + Duration::from_secs(count.min(500) as u64),
    }
}
/// How high the row with buttons above the text is.
pub const TOOLS: Pixels = px(33.);

actions!(wiki_edit, [Edit, Publish, PublishWithComment, OnlyRead]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Edit a page",
        shortcuts: &[
            Shortcut {
                name: "Edit the page",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["e"],
                action: || Box::new(Edit),
            },
            Shortcut {
                name: "Publish",
                side: Some(Side::Confluence),
                place: Place::PageEditor,
                keys: &["secondary-enter"],
                action: || Box::new(Publish),
            },
            Shortcut {
                name: "Publish with a comment",
                side: Some(Side::Confluence),
                place: Place::PageEditor,
                keys: &["secondary-shift-enter"],
                action: || Box::new(PublishWithComment),
            },
            Shortcut {
                name: ONLY_READ,
                side: Some(Side::Confluence),
                place: Place::AlsoWhileTyping,
                keys: &["secondary-shift-e"],
                action: || Box::new(OnlyRead),
            },
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &Edit, window, cx| shell.edit_page(window, cx)))
            .on_action(cx.listener(|shell, _: &Publish, window, cx| {
                shell.in_editor(
                    |it, window, cx| it.publish(Default::default(), window, cx),
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|shell, _: &PublishWithComment, window, cx| {
                shell.in_editor(EditPage::ask_comment, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &OnlyRead, window, cx| {
                shell.turn_only_read(window, cx);
            }))
    },
};

/// A part of the row above an open editor.
pub type Slot = fn(&EditPage, &mut Window, &mut Context<EditPage>) -> Option<AnyElement>;

/// From left to right, in the place of the buttons of the page. A feature adds a line.
pub const BAR: &[Slot] = &[
    edit_bar::state,
    edit_bar::preview,
    edit_bar::more,
    edit_bar::close,
    edit_bar::publish,
];

/// What goes along with a publish.
#[derive(Clone, Default)]
pub struct How {
    pub comment: String,
    /// The editor stays open.
    pub stays: bool,
}

/// What is in the place of the editor.
#[derive(Default)]
pub enum Shows {
    #[default]
    Editor,
    /// The page as readers will see it.
    Preview(Entity<Reader>),
    /// What this person changed, or what someone else did.
    Changes(Entity<Comparison>),
}

/// With less than this, the form of a macro comes below the text instead of beside it.
const BESIDE: Pixels = px(720.);

/// Next to the text, to start from one.
struct OpenTemplates {
    list: Entity<Templates>,
    /// Nobody asked for it, so it goes away when someone writes.
    is_by_itself: bool,
    _said: Subscription,
}

/// Someone else published the page.
pub struct News {
    pub who: SharedString,
    pub at: DateTime<Utc>,
}

/// Comments whose words are gone.
pub struct LostComments {
    marks: Vec<String>,
    pub text: SharedString,
    /// The step that did it to the last ones, for as long as that is the last step.
    step: Option<usize>,
}

#[cfg(test)]
impl LostComments {
    pub fn count(&self) -> usize {
        self.marks.len()
    }
}

/// The writing, and the number of the last text that it stored.
struct Keeping {
    writing: Writing,
    last: u64,
}

/// What the editor has now.
enum Letters {
    /// The same as when the copy got it.
    Known(Arc<Text>),
    Typed {
        title: String,
        text: Snapshot,
    },
}

impl Letters {
    fn text(self) -> Text {
        match self {
            Letters::Known(text) => Text::clone(&text),
            Letters::Typed { title, text } => Text {
                title,
                doc: text.document(),
                version: None,
            },
        }
    }
}

pub struct EditPage {
    pub id: u64,
    pub page: WeakEntity<PageView>,
    pub(super) shell: WeakEntity<Shell>,
    pub(super) copy: WikiCopy,
    /// Where it goes, for a page that is only here until it is published.
    pub first: Option<DraftPlace>,
    /// This person knows that what it was below is gone.
    pub knows_lost: bool,
    /// What it is, and in which space. Titles are only taken there.
    of: Option<(Kind, u64)>,
    /// It is a live doc that Confluence has or gets, so there is nothing to publish.
    pub is_live: bool,
    /// Something of it waits to go to Confluence.
    pub waits: bool,
    /// What is only here doesn't go by itself, because this person took it back, or wrote it before
    /// this was a live doc. See [`Stored::is_back`].
    pub is_back: bool,
    /// It waits for a pause.
    is_held: bool,
    /// See [`edit_bar::way`]. The page fills it in.
    pub way: edit_bar::Way,
    /// It opened by itself. Until someone goes into it, their keys do what they do on a page.
    pub is_resting: bool,
    /// This person closed the line about what others write. In a live doc it comes all the time.
    is_news_known: bool,
    /// The title that Confluence has.
    title_there: Option<String>,
    /// The title that the tree has of a page that is only here.
    title_told: String,
    pub title: Entity<TextEditor>,
    pub text: Entity<TextEditor>,
    keeping: Arc<Mutex<Keeping>>,
    known: Arc<Text>,
    /// Counts the changes, and which one `known` is.
    typed: u64,
    known_at: u64,
    /// Counts what went to the copy. Only the last answer counts.
    sent: u64,
    is_storing: bool,
    /// The dialog that is about a place in the text. That place has to stay until it closes.
    pub(super) asks: Option<AnyWeakEntity>,
    /// What someone pasted waits for its files.
    pub(super) is_pasting: bool,
    /// On its way out, or to an answer that changes the text. Until then nothing else is stored.
    is_busy: bool,
    /// It is thrown away or published, so nothing goes to the copy any more.
    is_done: bool,
    /// The copy didn't take the last text.
    pub has_trouble: bool,
    pub is_conflict: bool,
    pub has_draft: bool,
    /// Something of someone else came in the text since the last time this person looked at the line.
    pub came_in: bool,
    pub news: Option<News>,
    /// The version that this person knows about. Its number can go down, so by its moment.
    seen: Option<DateTime<Utc>>,
    /// What was published when this person last knew all of it, for what someone else changed.
    base: Option<Arc<Text>>,
    pub lost: Option<LostComments>,
    /// About the title.
    pub problem: Option<SharedString>,
    /// It isn't in Confluence any more, as far as this person can see.
    pub is_gone: bool,
    pub shows: Shows,
    /// Of the lines of the page.
    width: adf::Width,
    /// The settings of a macro in the text.
    pub form: Option<(Entity<MacroForm>, [Subscription; 2])>,
    templates: Option<OpenTemplates>,
    room: Rc<Cell<Pixels>>,
    /// There is little room for the buttons.
    pub is_tight: bool,
    /// Something that this person published is on its way.
    pub is_going: bool,
    /// The first and last change since it opened.
    worked: Option<(Instant, Instant)>,
    had_draft: bool,
    _timer: Option<Task<()>>,
    /// Looks whether the title is free.
    _looking: Option<Task<()>>,
    _listening: [Subscription; 7],
}

impl EditPage {
    fn new(
        page: &PageView,
        this: WeakEntity<PageView>,
        (writing, opened): (Writing, Opened),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EditPage {
        let about = editor::About {
            name: "Title".into(),
            hint: "Give this page a title".into(),
            plain: true,
            page: true,
            ..editor::About::default()
        };
        let title = Value::String(opened.text.title.clone());
        let title = cx.new(|cx| TextEditor::new(Some(&title), about, window, cx));
        let is_live = is_live(page);
        let about = editor::About {
            name: "Text of the page".into(),
            hint: "Write something, or type / to insert".into(),
            people: page.people(cx),
            pictures: page.around.clone(),
            item: Some(format!("page {}", page.id)),
            page: true,
            width: page.text_width(),
            ..editor::About::default()
        };
        let text = cx.new(|cx| TextEditor::new(Some(&opened.text.doc), about, window, cx));
        let space = page.about.as_ref().and_then(|it| it.space.as_ref());
        if let Some(key) = space.map(|it| it.key.clone()) {
            let site = page.site.clone();
            let address =
                move |title: &str| by_title(&site, &key, title).map_or(String::new(), String::from);
            text.update(cx, |it, _| it.link_pages(Arc::new(address)));
        }
        let focus = [&title, &text].map(|it| it.focus_handle(cx));
        let listening = [
            cx.subscribe_in(&title, window, |this, _, event, window, cx| match event {
                RichTextEvent::Changed => {
                    this.changed(cx);
                    this.look_at_title(cx);
                }
                // Enter goes on with the text.
                RichTextEvent::Save => this.text.focus_handle(cx).focus(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                RichTextEvent::Changed => {
                    this.changed(cx);
                    this.check_form(window, cx);
                    // Someone who writes doesn't start from one.
                    let is_open = this.templates.as_ref().is_some_and(|it| it.is_by_itself);
                    if is_open && !this.text.read(cx).is_empty() {
                        this.close_templates(window, cx);
                    }
                }
                RichTextEvent::SetUp(at, came) => this.set_up(*at, *came, window, cx),
                RichTextEvent::Wants(wants) => this.does(wants, window, cx),
                RichTextEvent::Files(_) | RichTextEvent::Picture(_) => {
                    this.end_form(window, cx);
                    if this.imports(event, window, cx) {
                        return;
                    }
                    let at = this.text.read(cx).editor().selection().head;
                    this.take_files(event.clone(), edit_media::Goes::In(at), window, cx);
                }
                _ => {}
            }),
            cx.on_blur(&focus[0], window, |this, _, cx| this.store_changes(cx)),
            cx.on_blur(&focus[1], window, |this, _, cx| this.store_changes(cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.store_changes(cx);
                }
            }),
            cx.on_focus(&focus[0], window, |this, _, _| this.is_resting = false),
            cx.on_focus(&focus[1], window, |this, _, _| this.is_resting = false),
        ];
        cx.on_release(|this, cx| {
            this.let_go(cx);
        })
        .detach();
        let version = page.about.as_ref().and_then(|it| it.content.version);
        let conflict = page.copy.read(|store| store.conflict(page.id));
        let content = page.about.as_ref().map(|it| &it.content);
        let mut editor = EditPage {
            id: page.id,
            page: this,
            shell: page.shell.clone(),
            copy: page.copy.clone(),
            first: page.first,
            knows_lost: false,
            of: content.map(|it| (it.kind, it.space)),
            is_live,
            waits: page.publish.is_some(),
            is_back: is_live && opened.draft.is_some(),
            is_held: page
                .publish
                .as_ref()
                .is_some_and(|it| it.is_held(Utc::now())),
            way: edit_bar::Way::Free,
            is_resting: false,
            is_news_known: false,
            title_there: content.map(|it| it.title.clone()),
            title_told: opened.text.title.trim().into(),
            title,
            text,
            keeping: Arc::new(Mutex::new(Keeping { writing, last: 0 })),
            known: Arc::new(opened.text),
            typed: 0,
            known_at: 0,
            sent: 0,
            is_storing: false,
            asks: None,
            is_pasting: false,
            is_busy: false,
            is_done: false,
            has_trouble: false,
            // The draft can have been in conflict before.
            is_conflict: matches!(conflict, Ok(Some(Some(_)))),
            has_draft: opened.draft.is_some(),
            came_in: false,
            news: None,
            seen: version.map(|it| it.at),
            base: published(&page.copy, page.id),
            lost: None,
            problem: None,
            is_gone: false,
            shows: Shows::Editor,
            width: page.text_width(),
            form: None,
            templates: None,
            room: Rc::default(),
            is_tight: false,
            is_going: false,
            worked: None,
            had_draft: opened.draft.is_some(),
            _timer: None,
            _looking: None,
            _listening: listening,
        };
        // What was written before can have a title that is taken by now.
        editor.look_at_title(cx);
        editor
    }

    /// Also what isn't stored yet.
    pub fn title_now<'a>(&self, cx: &'a App) -> &'a str {
        self.title.read(cx).line().trim()
    }

    pub fn is_busy(&self) -> bool {
        self.is_busy || self.is_done
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        match &self.shows {
            // A new page starts with its title.
            Shows::Editor if self.first.is_some() && self.title_now(cx).is_empty() => {
                self.title.focus_handle(cx)
            }
            Shows::Editor => self.text.focus_handle(cx),
            Shows::Preview(reader) => reader.focus_handle(cx),
            Shows::Changes(it) => it.focus_handle(cx),
        }
    }

    pub fn comparison(&self) -> Option<Entity<Comparison>> {
        match &self.shows {
            Shows::Changes(it) => Some(it.clone()),
            _ => None,
        }
    }

    /// This person knows what is published now.
    pub fn knows_all(&mut self) {
        self.is_news_known = true;
        (self.news, self.came_in) = (None, false);
        self.base = published(&self.copy, self.id);
    }

    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let text = self.text.focus_handle(cx);
        let all = [self.focus(cx), text, self.title.focus_handle(cx)];
        all.iter().any(|it| it.contains_focused(window, cx))
    }

    // The text and the copy.

    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        self.typed += 1;
        self.is_resting = false;
        let now = cx.background_executor().now();
        self.worked = Some((self.worked.map_or(now, |it| it.0), now));
        self.find_lost(cx);
        self.wait(REST, cx);
        cx.notify();
    }

    /// Stores it in a moment, counted from the first letter that isn't stored.
    fn wait(&mut self, time: Duration, cx: &mut Context<Self>) {
        if self._timer.is_some() || self.is_done {
            return;
        }
        self._timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                this._timer = None;
                this.store(cx);
            });
        }));
    }

    fn store_changes(&mut self, cx: &mut Context<Self>) {
        if self.typed != self.known_at {
            self.store(cx);
        }
    }

    /// Stores what is there, also when nobody typed: something can have come in.
    pub fn store(&mut self, cx: &mut Context<Self>) {
        if self.is_done {
            return;
        }
        if self.is_storing || self.is_busy {
            return self.wait(REST, cx);
        }
        self.is_storing = true;
        self._timer = None;
        let goes = self.saves(cx).then_some(Goes::Soon);
        let storing = self.write(false, saving(self.is_live, goes), cx);
        cx.spawn(async move |this, cx| {
            let answer = storing.await;
            let _ = this.update(cx, |this, cx| {
                this.is_storing = false;
                if let Some((number, (stored, is_saved))) = this.answered(answer, cx) {
                    this.stored((number, stored), cx);
                    this.saved(is_saved, cx);
                }
            });
        })
        .detach();
    }

    /// What was here before the editor goes to Confluence as if someone just typed it. Something that
    /// they took back stays, see [`EditPage::is_back`].
    fn goes_as_it_is(&mut self, cx: &mut Context<Self>) {
        if self.is_live {
            self.typed += 1;
            self.store(cx);
        }
    }

    /// The page said that everyone sees it when this person goes on with it.
    fn sends(&mut self, cx: &mut Context<Self>) {
        // About a page that line says something else, and it can become a live doc later.
        if self.is_live {
            self.keeping().writing.sends();
            self.goes_as_it_is(cx);
        }
    }

    /// Whether the copy doesn't have the last letters yet.
    pub fn is_typing(&self) -> bool {
        self.typed != self.known_at
    }

    /// Whether what is stored now goes to Confluence by itself: something that someone typed in a
    /// live doc, with a title that it can have.
    fn saves(&self, cx: &App) -> bool {
        self.is_live && self.typed != self.known_at && self.problem_of_title(cx).is_none()
    }

    /// Sync hears of it, because only then it knows when it has to go.
    fn saved(&mut self, is_saved: bool, cx: &mut Context<Self>) {
        if is_saved {
            let (id, is_first) = (self.id, !self.waits);
            (self.waits, self.is_held) = (true, true);
            let tell = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                // It is another edit each time, and without a connection sync says nothing about
                // it. The buttons in the list and on the page would be about one that is gone.
                match is_first {
                    true => shell.send_wiki_edits(cx),
                    false => {
                        shell.read_wiki_edits(cx);
                        shell.look_at_wiki_edits();
                    }
                }
                for page in shell.wiki_pages() {
                    if page.read(cx).id == id {
                        page.update(cx, |page, cx| page.read_publish(cx));
                    }
                }
            };
            self.with_shell(tell, cx);
            cx.notify();
        }
    }

    /// A live doc goes to Confluence now, without waiting for a pause.
    fn save(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let goes = self.problem_of_title(cx).is_none().then_some(Goes::Now);
        let saving = self.write(false, saving(self.is_live, goes), cx);
        let act = move |this: &mut Self,
                        (number, (stored, is_saved)): (u64, (Stored, bool)),
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            this.stored((number, stored), cx);
            this.saved(is_saved, cx);
            this.is_held &= !is_saved;
            // Someone can have typed on.
            if then == Then::Leave && number == this.typed {
                this.leave(window, cx);
            }
        };
        self.then(saving, act, window, cx);
    }

    /// Runs this with the letters as they are now, and nothing older after it. After one that `ends`
    /// it, nothing at all. The answer is for [`EditPage::answered`].
    fn write<T: Send + 'static>(
        &mut self,
        ends: bool,
        act: impl FnOnce(&mut Writing, &mut Store, &Text) -> Result<T, StoreError> + Send + 'static,
        cx: &App,
    ) -> Task<Answer<T>> {
        self.sent += 1;
        let (sent, number) = (self.sent, self.typed);
        let (letters, keeping) = (self.letters(cx), self.keeping.clone());
        let last = if ends { u64::MAX } else { number };
        let act = move |it: &mut Store| keep(&keeping, (number, last), letters, it, act);
        let writing = self.copy.write(act, cx);
        cx.background_spawn(async move {
            Answer {
                sent,
                number,
                done: writing.await,
            }
        })
    }

    /// Waits for that, and goes on with it, or says that it didn't happen.
    fn then<T: 'static>(
        &mut self,
        writing: Task<Answer<T>>,
        act: impl FnOnce(&mut Self, (u64, T), &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.and_give(writing, act, window, cx).detach();
    }

    /// The same, with what `act` makes of it. Sync hears that it can have something to send, also
    /// when the page is gone from the screen by then.
    fn and_give<T: 'static, R: 'static>(
        &mut self,
        writing: Task<Answer<T>>,
        act: impl FnOnce(&mut Self, (u64, T), &mut Window, &mut Context<Self>) -> R + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<R>> {
        self.is_busy = true;
        cx.notify();
        let shell = self.shell.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = writing.await;
            let _ = shell.update(cx, |shell, cx| shell.send_wiki_edits(cx));
            let given = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                if !matches!(answer.done, Some(Ok(_))) {
                    this.say(NOT_NOW, cx);
                }
                let done = this.answered(answer, cx)?;
                Some(act(this, done, window, cx))
            });
            given.ok().flatten()
        })
    }

    /// Gives links in the text another address. `false` when that can't happen now, and `None` when
    /// there is no such link.
    pub(super) fn change_links(
        &mut self,
        to: &dyn Fn(&str) -> Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let mut doc = self.doc(cx);
        if !change_links(&mut doc, to) {
            return None;
        }
        if self.is_busy() || self.is_in_use(cx) {
            return Some(false);
        }
        self.text.update(cx, |it, cx| it.take(&doc, cx));
        self.changed(cx);
        Some(true)
    }

    /// Until something that comes late can go in the text. `false` when the editor closed.
    pub(super) async fn until_free(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> bool {
        loop {
            let now = this.read_with(cx, |it, cx| (it.is_done, it.is_busy || it.is_in_use(cx)));
            match now {
                Err(_) | Ok((true, _)) => return false,
                Ok((_, false)) => return true,
                Ok(_) => cx.background_executor().timer(SOON).await,
            }
        }
    }

    /// The text as it is now, also what isn't stored.
    pub(super) fn doc(&self, cx: &App) -> Value {
        self.letters(cx).text().doc
    }

    fn letters(&self, cx: &App) -> Letters {
        match self.typed == self.known_at {
            true => Letters::Known(self.known.clone()),
            false => Letters::Typed {
                title: self.title.read(cx).line().trim().into(),
                text: self.text.read(cx).snapshot(),
            },
        }
    }

    /// What the copy said. `None` when there is a newer question, or when it didn't work, and then
    /// it goes again.
    fn answered<T>(&mut self, answer: Answer<T>, cx: &mut Context<Self>) -> Option<(u64, T)> {
        if answer.sent != self.sent {
            return None;
        }
        cx.notify();
        match answer.done {
            Some(Ok(Some((text, done)))) => {
                self.has_trouble = false;
                (self.known, self.known_at) = (Arc::new(text), answer.number);
                if self.typed != self.known_at {
                    self.wait(REST, cx);
                }
                Some((answer.number, done))
            }
            // An older text than the one that is there.
            Some(Ok(None)) => None,
            None | Some(Err(_)) => {
                self.has_trouble = true;
                self._timer = None;
                self.wait(AGAIN, cx);
                None
            }
        }
    }

    fn stored(&mut self, (number, stored): (u64, Stored), cx: &mut Context<Self>) {
        self.is_conflict = stored.is_conflict;
        self.has_draft = stored.has_draft;
        self.is_back = stored.is_back;
        if !self.is_done && matches!(self.shows, Shows::Editor) {
            // The page can be what asked for this.
            let this = cx.weak_entity();
            cx.defer(move |cx| _ = this.update(cx, |this, cx| this.show_macros(cx)));
        }
        self.say_lost(stored.lost, None, cx);
        let title = self.known.title.trim();
        if let (Some(first), true) = (self.first, self.title_told != title) {
            self.title_told = title.into();
            let news = WikiEvent::Tree(first.spot.space);
            self.with_shell(move |shell, cx| shell.on_wiki(news, cx), cx);
        }
        let Some(new) = stored.text else { return };
        if self.typed != number || self.is_in_use(cx) {
            // The copy gives it again.
            return self.wait(REST, cx);
        }
        self.keeping().writing.took();
        self.take(new, cx);
        self.came_in = true;
    }

    /// Someone is in the middle of something that goes by a place in the text, so no other text can
    /// come in now.
    fn is_in_use(&self, cx: &App) -> bool {
        let is_busy = |it: &Entity<TextEditor>| it.read(cx).is_busy();
        let asks = self.asks.as_ref().and_then(|it| it.upgrade());
        asks.is_some() || is_busy(&self.title) || is_busy(&self.text)
    }

    fn keeping(&self) -> std::sync::MutexGuard<'_, Keeping> {
        self.keeping.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The editor goes on with this text, that the copy has too.
    fn take(&mut self, new: Text, cx: &mut Context<Self>) {
        if new.title != self.known.title {
            let title = Value::String(new.title.clone());
            self.title.update(cx, |it, cx| it.take(&title, cx));
        }
        self.text.update(cx, |it, cx| it.take(&new.doc, cx));
        self.known = Arc::new(new);
        self.known_at = self.typed;
        // Undo starts again.
        if let Some(lost) = &mut self.lost {
            lost.step = None;
        }
        cx.notify();
    }

    /// Stores it before going on, for when there is no later. `false` when that didn't work.
    pub fn save_now(&mut self, cx: &App) -> bool {
        if self.is_done {
            return true;
        }
        if self.typed == self.known_at {
            let id = self.id;
            // It is stored already, so sync only has it later when this doesn't work.
            if self.is_held {
                let done = self.copy.write_now(|store| store.live_goes(id));
                self.is_held = !matches!(done, Some(Ok(())));
            }
            return true;
        }
        let goes = self.saves(cx).then_some(Goes::Now);
        let (number, letters) = (self.typed, self.letters(cx));
        let (keeping, is_live) = (self.keeping.clone(), self.is_live);
        let stored = self.copy.write_now(|store| {
            let saving = saving(is_live, goes);
            keep(&keeping, (number, number), letters, store, saving)
        });
        match stored {
            Some(Ok(Some((text, _)))) => (self.known, self.known_at) = (Arc::new(text), number),
            // The copy has a newer one.
            Some(Ok(None)) => {}
            None | Some(Err(_)) => return false,
        }
        true
    }

    /// The editor goes from the screen. What the copy doesn't take now, it gets later.
    pub(super) fn let_go(&mut self, cx: &App) {
        if !self.save_now(cx) {
            self.keep_trying(cx);
        }
        self.send_live(cx);
    }

    /// Someone went to another screen, and this editor waits behind it. A live doc doesn't.
    pub(super) fn leave_live(&mut self, cx: &App) {
        if self.is_live && (self.is_held || self.is_typing()) && self.save_now(cx) {
            self.send_live(cx);
        }
    }

    fn send_live(&self, cx: &App) {
        if self.is_live {
            let shell = self.shell.clone();
            // The main window can be what asks for this.
            cx.spawn(async move |cx| shell.update(cx, |shell, cx| shell.send_wiki_edits(cx)))
                .detach();
        }
    }

    /// The editor is gone from the screen, and the copy didn't take its last letters.
    fn keep_trying(&self, cx: &App) {
        let text = Arc::new(self.letters(cx).text());
        let number = self.typed;
        let goes = self.saves(cx).then_some(Goes::Now);
        let (keeping, is_live) = (self.keeping.clone(), self.is_live);
        let act = move |copy: &WikiCopy| {
            let letters = Letters::Known(text.clone());
            let numbers = (number, number);
            let stored = copy
                .write_now(|store| keep(&keeping, numbers, letters, store, saving(is_live, goes)));
            matches!(stored, Some(Ok(_)))
        };
        try_later(self.id, Rc::new(act), &self.copy, &self.shell, cx);
    }

    // Comments that lost their words.

    fn find_lost(&mut self, cx: &mut Context<Self>) {
        let lost = self.text.update(cx, |it, _| it.take_lost());
        let step = self.text.read(cx).steps();
        self.say_lost(lost, Some(step), cx);
        let Some(lost) = &mut self.lost else { return };
        if lost.step != Some(step) {
            lost.step = None;
        }
        // An undo brought some back.
        let (text, count) = (self.text.read(cx), lost.marks.len());
        lost.marks.retain(|it| !text.has_comment(it));
        if lost.marks.is_empty() {
            self.lost = None;
        } else if lost.marks.len() < count {
            lost.text = words_for_lost(&self.copy, self.id, &lost.marks);
        }
    }

    pub fn say_lost(&mut self, marks: Vec<String>, step: Option<usize>, cx: &mut Context<Self>) {
        if marks.is_empty() {
            return;
        }
        // Those from before are still without their words.
        let mut all = self.lost.take().map_or(Vec::new(), |it| it.marks);
        all.extend(marks);
        all.sort();
        all.dedup();
        let text = words_for_lost(&self.copy, self.id, &all);
        self.lost = Some(LostComments {
            marks: all,
            text,
            step,
        });
        cx.notify();
    }

    /// Whether "Undo" gives the comments their words back.
    pub fn can_undo_lost(&self) -> bool {
        self.lost.as_ref().is_some_and(|it| it.step.is_some())
    }

    pub fn undo_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text
            .update(cx, |it, cx| it.run(&Command::Undo, window, cx));
        self.focus(cx).focus(window, cx);
        cx.notify();
    }

    // What someone does.

    /// Another version came in, or an edit went out.
    pub fn hear(&mut self, page: &PageView, cx: &mut Context<Self>) {
        self.is_gone &= page.about.is_none();
        self.knows(page);
        self.width = page.text_width();
        self.text.update(cx, |it, cx| it.set_width(self.width, cx));
        if let Some(about) = &page.about
            && let Some(version) = about.content.version
            && self.seen.is_none_or(|seen| seen < version.at)
        {
            self.seen = Some(version.at);
            let is_me = about.content.changed_by.as_ref() == Some(&page.me);
            if is_me && self.news.is_none() && !self.is_conflict {
                self.base = published(&self.copy, self.id);
            }
            if !is_me && !(self.is_live && self.is_news_known) {
                let who = about.changed_by.clone();
                self.news = Some(News {
                    who: who.unwrap_or("Someone".into()),
                    at: version.at,
                });
            }
        }
        self.store(cx);
        cx.notify();
    }

    pub fn page_is_gone(&mut self, cx: &mut Context<Self>) {
        self.is_gone = true;
        cx.notify();
    }

    /// Where and as what this page is published can have changed.
    pub fn knows(&mut self, page: &PageView) {
        let was_new = self.first.is_some_and(|it| it.spot.make == MakeAs::LiveDoc);
        self.first = page.first;
        self.is_live = is_live(page);
        // What someone typed while it was being made goes like the rest.
        if was_new && self.is_live {
            self.keeping().writing.sends();
        }
        self.waits = page.publish.is_some();
        if let Some(content) = page.about.as_ref().map(|it| &it.content) {
            self.of = Some((content.kind, content.space));
            self.title_there = Some(content.title.clone());
        }
    }

    /// The same as far as this knows by now, to draw it.
    pub fn has_bad_title(&self, cx: &App) -> bool {
        self.problem.is_some() || problem_of_title(self.title_now(cx)).is_some()
    }

    /// What is wrong with the title, for who wants to publish.
    pub fn problem_of_title(&self, cx: &App) -> Option<SharedString> {
        let title = self.title.read(cx).line().trim();
        if let Some(problem) = problem_of_title(title) {
            return Some(problem.into());
        }
        // The place can still change, so that is a question for what asks about it.
        if self.first.is_some() {
            return None;
        }
        let look = self.taken(title.to_string())?;
        self.copy.read(look).ok().flatten().flatten()
    }

    /// Whether something else in the space has this title. `None` when nobody has to look.
    fn taken(
        &self,
        title: String,
    ) -> Option<impl FnOnce(&Store) -> Result<Option<SharedString>, StoreError> + Send + use<>>
    {
        let ((kind, space), id) = (self.of?, self.id);
        let is_same = self.first.is_none()
            && self
                .title_there
                .as_ref()
                .is_some_and(|it| it.trim() == title);
        (!title.is_empty() && !is_same).then_some(move |store: &Store| {
            if store.title_taken((kind, space), &title, id)?.is_none() {
                return Ok(None);
            }
            let name = store
                .space(space)?
                .map_or("this space".into(), |it| it.name);
            Ok(Some(title_taken_text(kind, &name).into()))
        })
    }

    /// Says it below the title when another page has this one, some time before it is published.
    pub fn look_at_title(&mut self, cx: &mut Context<Self>) {
        self.set_problem(None, cx);
        let title = self.title.read(cx).line().trim().to_string();
        let Some(look) = self.taken(title.clone()) else {
            self._looking = None;
            return;
        };
        self._looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOOKS_AFTER).await;
            let looking = this.update(cx, |this, cx| this.copy.read_soon(look, cx));
            let Ok(looking) = looking else { return };
            let said = looking.await.ok().flatten().flatten();
            let _ = this.update(cx, |this, cx| {
                // Someone can have typed on.
                if said.is_some() && this.title.read(cx).line().trim() == title {
                    this.set_problem(said, cx);
                    cx.notify();
                }
            });
        }));
    }

    fn set_problem(&mut self, problem: Option<SharedString>, cx: &mut Context<Self>) {
        if self.problem != problem {
            self.problem = problem;
            // It stands below the title, which the text draws.
            self.text.update(cx, |it, cx| it.above_changed(cx));
        }
    }

    /// Whether it can go. Otherwise it says what has to happen first.
    fn can_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_busy || self.is_done {
            return false;
        }
        if self.is_pasting {
            self.say(edit_media::STILL_COMING, cx);
            return false;
        }
        let problem = self.problem_of_title(cx);
        self.set_problem(problem, cx);
        if self.problem.is_some() {
            self.show_editor(window, cx);
            // The title can be scrolled away.
            self.text.update(cx, |it, cx| it.go_to_top(cx));
            self.title.focus_handle(cx).focus(window, cx);
            return false;
        }
        if self.is_conflict {
            self.solve(window, cx);
        }
        !self.is_conflict
    }

    pub fn publish(&mut self, how: How, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return self.after_form(window, cx, |this, window, cx| this.publish(how, window, cx));
        }
        if !self.can_publish(window, cx) {
            return;
        }
        if self.is_live {
            return match self.is_conflict {
                true => self.solve(window, cx),
                false => {
                    // They ask for it, and the line above the text says what it does.
                    if self.is_back {
                        self.keeping().writing.sends();
                    }
                    self.save(Then::Stay, window, cx)
                }
            };
        }
        if let Some(place) = self.first_place() {
            return self.ask_where(place, how, window, cx);
        }
        let (comment, now) = (how.comment, Utc::now());
        let publishing = self.write(
            false,
            move |it, store, text| it.publish(store, text, comment.trim(), now),
            cx,
        );
        let act = move |this: &mut Self,
                        (number, (stored, done)): (u64, (Stored, _)),
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            this.stored((number, stored), cx);
            this.published(done, how.stays, window, cx);
        };
        self.then(publishing, act, window, cx);
    }

    /// `None` for a page that Confluence has, or gets.
    fn first_place(&self) -> Option<DraftPlace> {
        self.first?;
        self.copy.read(|store| store.draft_place(self.id)).ok()??
    }

    /// Asks where a new page goes, and as what. A live doc goes where it was started: for that
    /// nobody has to choose who sees which version.
    fn ask_where(
        &mut self,
        place: DraftPlace,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.title.read(cx).line().trim().to_string();
        let (id, spot) = (self.id, place.spot);
        let why = self
            .copy
            .read(|store| store.why_not_there(id, &title, &spot));
        let Ok(Some(why)) = why else {
            return self.say(first_publish::CANT_READ, cx);
        };
        if spot.make == MakeAs::LiveDoc && why.is_none() && !place.is_lost {
            return self.publish_first(spot, How::default(), window, cx);
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let this = cx.entity();
        window.defer(cx, move |window, cx| {
            let finder = shell.read(cx).wiki.finder.clone();
            first_publish::open(this, place, title, how.stays, finder, window, cx);
        });
    }

    /// Publishes a page that was only here.
    pub fn publish_first(
        &mut self,
        spot: Spot,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy || self.is_done {
            return self.say(NOT_NOW, cx);
        }
        // Nothing changes for who types in a live doc when Confluence gets it.
        let stays = how.stays || spot.make == MakeAs::LiveDoc;
        let (id, comment, now) = (self.id, how.comment, Utc::now());
        let publishing = self.write(
            false,
            move |it, store, text| {
                let stored = it.store(store, text, now)?;
                let done = match stored.is_conflict {
                    true => Err(NotNow::SolveFirst),
                    false => store.create(id, &spot, comment.trim(), now)?,
                };
                Ok((stored, done))
            },
            cx,
        );
        let act = move |this: &mut Self,
                        (number, (stored, done)): (u64, (Stored, _)),
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            this.stored((number, stored), cx);
            // It can have another place in the tree now, or none.
            let news = WikiEvent::Tree(spot.space);
            this.with_shell(move |shell, cx| shell.on_wiki(news, cx), cx);
            this.published(done, stays, window, cx);
        };
        self.then(publishing, act, window, cx);
    }

    /// "Publish as", before it is published.
    pub fn becomes(&mut self, make: MakeAs, cx: &mut Context<Self>) {
        let (id, page) = (self.id, self.page.clone());
        let changing = self
            .copy
            .write(move |store| store.draft_becomes(id, make), cx);
        cx.spawn(async move |this, cx| {
            let done = changing.await;
            let _ = page.update(cx, |page, cx| page.read(cx));
            let _ = this.update(cx, |this, cx| {
                match done {
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(why))) => return this.say(why.to_string(), cx),
                    _ => return this.say(NOT_NOW, cx),
                }
                let _ = page.read_with(cx, |page, _| this.knows(page));
                if let Some(first) = this.first {
                    let news = WikiEvent::Tree(first.spot.space);
                    this.with_shell(move |shell, cx| shell.on_wiki(news, cx), cx);
                }
                this.look_at_title(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Someone goes on with something else, see [`Store::leave_draft`].
    pub(super) fn leave_draft(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<Option<Result<Left, StoreError>>> {
        let (id, now) = (self.id, Utc::now());
        let leaving = self.write(
            false,
            move |it, store, text| {
                it.store(store, text, now)?;
                store.leave_draft(id, now)
            },
            cx,
        );
        cx.background_spawn(async move {
            match leaving.await.done? {
                Ok(Some((_, left))) => Some(Ok(left)),
                // The copy has a newer text.
                Ok(None) => Some(Ok(Left::Stays)),
                Err(error) => Some(Err(error)),
            }
        })
    }

    /// "Delete draft" of a page that is only here. Nothing is stored after it, until
    /// [`EditPage::goes_on`].
    pub(super) fn throw_draft(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<Option<Result<Result<Thrown, NotNow>, StoreError>>> {
        let (id, now) = (self.id, Utc::now());
        self.is_busy = true;
        let throwing = self.write(
            false,
            move |it, store, text| {
                // What is there first, or "Undo" would miss the last letters.
                it.store(store, text, now)?;
                store.throw_draft(id, now)
            },
            cx,
        );
        cx.background_spawn(async move {
            match throwing.await.done? {
                Ok(Some((_, thrown))) => Some(Ok(thrown)),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            }
        })
    }

    pub(super) fn goes_on(&mut self, cx: &mut Context<Self>) {
        self.is_busy = false;
        self.wait(REST, cx);
        cx.notify();
    }

    fn published(
        &mut self,
        done: Result<i64, NotNow>,
        stays: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match done {
            Err(NotNow::SolveFirst) => return self.solve(window, cx),
            Err(why @ NotNow::Nothing) => self.say(why.to_string(), cx),
            Err(why) => return self.say(why.to_string(), cx),
            Ok(_) => {}
        }
        self.has_draft = false;
        (self.worked, self.had_draft) = (None, false);
        if !stays && self.typed == self.known_at {
            return self.leave(window, cx);
        }
        let page = self.page.clone();
        // The page reads this editor.
        cx.defer(move |cx| {
            let _ = page.update(cx, |page, cx| {
                page.read(cx);
                // It can be a live doc of Confluence now.
                page.tell_editor(cx);
            });
        });
    }

    /// "Publish with a comment".
    pub fn ask_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_live {
            return self.publish(How::default(), window, cx);
        }
        if self.form.is_some() {
            return self.after_form(window, cx, Self::ask_comment);
        }
        if !self.can_publish(window, cx) {
            return;
        }
        // That asks for a comment too.
        match self.first_place() {
            Some(place) => self.ask_where(place, How::default(), window, cx),
            None => ask::comment(cx.entity(), window, cx),
        }
    }

    /// "Close": the draft stays.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy || self.is_done {
            return;
        }
        if self.form.is_some() {
            return self.after_form(window, cx, Self::close);
        }
        if self.is_live {
            return self.save(Then::Leave, window, cx);
        }
        let now = Utc::now();
        let storing = self.write(false, move |it, store, text| it.store(store, text, now), cx);
        let act = |this: &mut Self,
                   (number, stored): (u64, Stored),
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            this.stored((number, stored), cx);
            let id = this.id;
            // Someone typed on. When it doesn't work, it stays open too, and says so.
            if number != this.typed {
                return this.with_shell(move |shell, cx| shell.leave_if_gone(id, cx), cx);
            }
            this.leave(window, cx);
            if this.first.is_some() {
                let act = move |store: &mut Store| store.leave_draft(id, Utc::now());
                this.with_shell(move |shell, cx| shell.put_away(id, false, act, cx), cx);
            }
        };
        self.then(storing, act, window, cx);
    }

    /// Nothing more goes to the copy.
    pub fn ends(&mut self) {
        self.is_done = true;
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_done = true;
        let (page, is_live) = (self.page.clone(), self.is_live);
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| {
                if is_live {
                    page.only_read.borrow_mut().insert(page.id);
                }
                page.leave_editor(window, cx);
            });
        });
    }

    /// "Discard changes", with a question when that is more than a minute of work.
    pub fn ask_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy || self.is_done {
            return;
        }
        if self.first.is_some() {
            let id = self.id;
            return self.with_shell(move |shell, cx| shell.delete_new_draft(id, cx), cx);
        }
        let time = self.worked.map(|(from, to)| to.duration_since(from));
        if !self.had_draft && time.is_none_or(|it| it <= MUCH_WORK) {
            return self.discard(window, cx);
        }
        let this = cx.weak_entity();
        let act = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.discard(window, cx));
        };
        confirm(
            "Discard your changes to this page?",
            ask::DISCARD,
            act,
            window,
            cx,
        );
    }

    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy || self.is_done {
            return self.say(NOT_NOW, cx);
        }
        let (id, now) = (self.id, Utc::now());
        // What is there first, or "Undo" would miss the last letters.
        let discarding = self.write(
            true,
            move |it, store, text| {
                it.store(store, text, now)?;
                store.discard(id)
            },
            cx,
        );
        let act = |this: &mut Self,
                   (_, gone): (u64, Vec<Layer>),
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            this.leave(window, cx);
            let page = this.page.clone();
            cx.defer(move |cx| _ = page.update(cx, |page, cx| page.discarded(gone, cx)));
        };
        self.then(discarding, act, window, cx);
    }

    /// Asks which of the two to keep where someone else changed the same.
    pub fn solve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy || self.is_done {
            return;
        }
        if self.typed != self.known_at {
            // The question is about the text as it is now.
            let storing = self.write(false, saving(self.is_live, None), cx);
            let act = |this: &mut Self,
                       (number, (stored, _)): (u64, (Stored, bool)),
                       window: &mut Window,
                       cx: &mut Context<Self>| {
                this.stored((number, stored), cx);
                // Typing can have solved it.
                if this.is_conflict {
                    this.ask_to_solve(window, cx);
                }
            };
            return self.then(storing, act, window, cx);
        }
        self.ask_to_solve(window, cx);
    }

    fn ask_to_solve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let question = self
            .copy
            .read(|store| store.conflict(id))
            .ok()
            .flatten()
            .flatten();
        let Some(question) = question else {
            // It is gone by now.
            return self.store(cx);
        };
        let (page, this) = (self.page.clone(), cx.weak_entity());
        let act = move |answered: Merge, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.solve_with(answered, window, cx))
                .unwrap_or_else(|_| Task::ready(ask::Answer::Failed))
        };
        window.defer(cx, move |window, cx| {
            ask::conflict(&page, question, "Use this", act, window, cx)
        });
    }

    fn solve_with(
        &mut self,
        answered: Merge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<ask::Answer> {
        if self.is_busy || self.is_done {
            return Task::ready(ask::Answer::Failed);
        }
        let (id, now) = (self.id, Utc::now());
        // What the copy did, also when something newer goes to it before this hears of it.
        let said = Arc::new(OnceLock::new());
        let says = said.clone();
        let solving = self.write(
            false,
            move |it, store, text| {
                let (stored, is_solved) = it.solve(store, text, &answered, now)?;
                let _ = says.set(match is_solved {
                    true => ask::Answer::Done,
                    false => ask::Answer::Changed(store.conflict(id)?),
                });
                Ok((stored, is_solved))
            },
            cx,
        );
        let act = |this: &mut Self,
                   (number, (stored, is_solved)): (u64, (Stored, bool)),
                   _: &mut Window,
                   cx: &mut Context<Self>| {
            this.stored((number, stored), cx);
            if is_solved {
                this.knows_all();
                this.goes_as_it_is(cx);
            }
        };
        let solving = self.and_give(solving, act, window, cx);
        cx.background_spawn(async move {
            solving.await;
            let said = Arc::into_inner(said).and_then(OnceLock::into_inner);
            said.unwrap_or(ask::Answer::Failed)
        })
    }

    // The settings of a macro.

    fn set_up(&mut self, at: TextSpot, came: Came, window: &mut Window, cx: &mut Context<Self>) {
        // The text and the page can be what asked for this.
        cx.defer_in(window, move |this, window, cx| {
            this.end_form(window, cx);
            let Some(found) = this.text.read(cx).macro_at(at) else {
                return;
            };
            let Some(settings) = Settings::of(&found) else {
                let name = name_of(&found);
                return this.say(format!("{name} can only be set up in the browser"), cx);
            };
            let Some(place) = this.place_of_form(cx) else {
                return;
            };
            this.close_templates(window, cx);
            let text = this.text.clone();
            let form = cx.new(|cx| MacroForm::new(text, (at, came), settings, place, window, cx));
            let listening = [
                cx.subscribe_in(&form, window, |this, _, _: &Closed, _, cx| {
                    this.form = None;
                    this.text.update(cx, |it, _| it.is_set_up = false);
                    cx.notify();
                }),
                cx.subscribe(&form, |this, _, _: &Applied, cx| this.show_macros(cx)),
            ];
            this.text.update(cx, |it, _| it.is_set_up = true);
            form.update(cx, |it, cx| it.focus_first(window, cx));
            this.form = Some((form, listening));
            this.show_macros(cx);
            cx.notify();
        });
    }

    fn place_of_form(&self, cx: &App) -> Option<OnPage> {
        let (page, shell) = (self.page.upgrade()?, self.shell.upgrade()?);
        let (page, shell) = (page.read(cx), shell.read(cx));
        let finder = shell.wiki.finder.clone();
        let space = page.about.as_ref().and_then(|it| it.space.as_ref());
        Some(OnPage {
            space: space.map(|it| it.key.clone()).unwrap_or_default(),
            title: self.title.read(cx).line().trim().into(),
            offers: FromCopy {
                finder: finder.clone(),
                jira: page.jira.clone(),
                archived: Rc::default(),
                among: None,
            },
            finder,
            questions: shell.editing.questions.clone(),
            me: shell.me(),
        })
    }

    /// The macros in the text are about the text as it is now.
    pub fn show_macros(&self, cx: &mut Context<Self>) {
        let doc = self.letters(cx).text().doc;
        if let Some(page) = self.page.upgrade() {
            let macros = page.read(cx).macros.clone();
            macros.set_text(Some(&doc), cx);
        }
    }

    /// Closes the form of a macro, and keeps what it says.
    pub fn end_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((form, _)) = self.form.take() {
            // The keyboard doesn't stay on something that isn't there.
            if form.focus_handle(cx).contains_focused(window, cx) {
                self.text.focus_handle(cx).focus(window, cx);
            }
            if let Some(why) = form.update(cx, |it, cx| it.end(window, cx)) {
                self.say(why, cx);
            }
            self.text.update(cx, |it, _| it.is_set_up = false);
            cx.notify();
        }
    }

    /// Closes the form, and does this once its last letters are in the text.
    fn after_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.end_form(window, cx);
        cx.defer_in(window, then);
    }

    /// Something changed in the text. Someone who goes on there is done with the form.
    fn check_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((form, _)) = &self.form else { return };
        let form = form.clone();
        cx.defer_in(window, move |this, window, cx| {
            let is_open = this.form.as_ref().is_some_and(|it| it.0 == form);
            let in_text = this.text.focus_handle(cx).is_focused(window);
            if is_open && (in_text || !form.read(cx).is_same_as_text(cx)) {
                this.end_form(window, cx);
            }
        });
    }

    /// Sets up the macro that the caret is in or on.
    pub fn set_up_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.text.read(cx).macro_here();
        match at {
            Some(at) => self
                .text
                .update(cx, |it, cx| it.set_up(at, Came::Before, window, cx)),
            None => self.say("Go to a macro in the text first", cx),
        }
    }

    // Templates.

    /// The list next to the text, for who asks for it.
    pub fn open_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return self.after_form(window, cx, Self::open_templates);
        }
        self.show_editor(window, cx);
        self.show_templates(None, false, window, cx);
    }

    /// `starts`: the template to begin with, by its id.
    fn show_templates(
        &mut self,
        starts: Option<String>,
        is_by_itself: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.templates {
            open.is_by_itself &= is_by_itself;
            let list = open.list.clone();
            list.focus_handle(cx).focus(window, cx);
            if let Some(id) = starts {
                list.update(cx, |it, cx| it.starts_with(id, window, cx));
            }
            return cx.notify();
        }
        let (shell, space) = (self.shell.clone(), self.of.map(|it| it.1));
        // The main window can be what asked for this.
        cx.defer_in(window, move |this, window, cx| {
            let is_wanted = this.templates.is_none() && this.form.is_none() && !this.is_done;
            if !is_wanted {
                return;
            }
            let place = templates::Place::Beside;
            let list = shell.update(cx, |shell, cx| {
                Templates::new(place, space, starts, shell, window, cx)
            });
            let Ok(list) = list else { return };
            let said = cx.subscribe_in(
                &list,
                window,
                |this, _, said: &Said, window, cx| match said {
                    Said::Close => this.close_templates(window, cx),
                    Said::Fill(fill) => this.start_from(fill.clone(), window, cx),
                },
            );
            if !is_by_itself {
                list.focus_handle(cx).focus(window, cx);
            }
            this.templates = Some(OpenTemplates {
                list,
                is_by_itself,
                _said: said,
            });
            cx.notify();
        });
    }

    fn close_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.templates.take() {
            // The keyboard doesn't stay on something that isn't there.
            if window.focused(cx).is_none() || open.list.read(cx).has_keyboard(window, cx) {
                self.focus(cx).focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Puts the text of a template in the page. In the place of other text only when someone says
    /// so, and undo brings that back.
    fn start_from(&mut self, fill: Fill, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return self.say("The page is being saved. Try it again", cx);
        }
        if fill.is_block || self.text.read(cx).is_empty() {
            return self.take_template(&fill, window, cx);
        }
        let this = cx.weak_entity();
        let title = "Put the template in the place of the whole text? Undo brings your text back.";
        let act = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.take_template(&fill, window, cx));
        };
        confirm(title, ("Replace the text", "Keep my text"), act, window, cx);
    }

    fn take_template(&mut self, fill: &Fill, window: &mut Window, cx: &mut Context<Self>) {
        self.close_templates(window, cx);
        let nodes = editor::templates::nodes(&fill.doc);
        self.text.update(cx, |text, cx| {
            text.focus_handle(cx).focus(window, cx);
            if !fill.is_block {
                text.run(&Command::SelectAll, window, cx);
            }
            text.act(Act::Paste(nodes), window, cx);
        });
        // A page that others read already keeps its own labels.
        if fill.labels.is_empty() || self.first.is_none() {
            return;
        }
        let (id, labels) = (self.id, fill.labels.clone());
        self.with_shell(
            move |shell, cx| {
                let act = move |store: &mut Store, now| {
                    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    plainly(store.set_labels(id, &labels, &[], now))
                };
                let changing = shell.change_around(id, act, cx);
                cx.spawn(async move |shell, cx| {
                    if let Err(why) = changing.await {
                        let said = format!("The page has no labels of the template. {why}");
                        let _ = shell.update(cx, |shell, cx| shell.say(said, cx));
                    }
                })
                .detach();
            },
            cx,
        );
    }

    // Looking at it in another way.

    pub fn show_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.shows, Shows::Editor) {
            self.shows = Shows::Editor;
            self.focus(cx).focus(window, cx);
            // The page can be what asked for this.
            cx.defer_in(window, |this, _, cx| this.show_macros(cx));
            cx.notify();
        }
    }

    /// The page as readers will see it.
    pub fn show_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return self.after_form(window, cx, Self::show_preview);
        }
        let doc = self.letters(cx).text().doc;
        if let Some(reader) = self.reader_of(&doc, cx) {
            self.shows = Shows::Preview(reader);
            self.focus(cx).focus(window, cx);
        }
    }

    /// What this person wrote, in what is published.
    pub fn show_my_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            return self.after_form(window, cx, Self::show_my_changes);
        }
        let Some(from) = published(&self.copy, self.id) else {
            return self.say("Nothing of this page is published yet", cx);
        };
        let mine = Arc::new(self.letters(cx).text());
        self.show_changes(
            ("what is published", from),
            ("your draft", mine),
            window,
            cx,
        );
    }

    /// What someone else changed since this person last knew what was published.
    pub fn show_their_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_form(window, cx);
        let now = published(&self.copy, self.id);
        let (Some(from), Some(to)) = (self.base.clone(), now) else {
            return self.say("Jirst can't read its copy of this page", cx);
        };
        let names = ("what you had", "what is published now");
        self.show_changes((names.0, from), (names.1, to), window, cx);
    }

    fn show_changes(
        &mut self,
        from: (&'static str, Arc<Text>),
        to: (&'static str, Arc<Text>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page.upgrade() else {
            return;
        };
        let sides = [from, to].map(|(name, text)| Named {
            name: name.into(),
            text,
        });
        // The page can be what asked for this.
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let comparing = page.read(cx).comparing();
            let comparison = comparing(sides, cx);
            let _ = this.update(cx, |this, cx| {
                this.shows = Shows::Changes(comparison);
                this.focus(cx).focus(window, cx);
                cx.notify();
            });
        });
    }

    fn reader_of(&self, doc: &Value, cx: &mut Context<Self>) -> Option<Entity<Reader>> {
        let page = self.page.upgrade()?.read(cx);
        let (blocks, macros) = (page.blocks_of(doc), page.macros.clone());
        // A table of contents is about the text that shows.
        macros.set_text(Some(doc), cx);
        cx.notify();
        Some(cx.new(|cx| Reader::new(blocks.into(), cx)))
    }

    /// Everything that someone wrote, for somewhere else.
    pub fn copy_text(&self, cx: &mut Context<Self>) {
        let text = self.letters(cx).text();
        let text = as_words(&text);
        self.with_shell(
            move |shell, cx| shell.copy_text(text, "Copied your text".into(), cx),
            cx,
        );
    }

    pub fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.with_shell(move |shell, cx| shell.say(text, cx), cx);
    }

    /// Something that the page does. It looks at this editor meanwhile.
    pub fn in_page(
        &self,
        act: impl FnOnce(&mut PageView, &mut Window, &mut Context<PageView>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let page = self.page.clone();
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| act(page, window, cx));
        });
    }

    pub(super) fn with_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        cx.defer(move |cx| _ = shell.update(cx, act));
    }
}

/// What is wrong with a title, for who wants to publish.
pub fn problem_of_title(title: &str) -> Option<&'static str> {
    match title.chars().count() {
        0 => Some("Give this page a title first"),
        count if count > LONGEST_TITLE => Some("A title has at most 255 characters"),
        _ => None,
    }
}

fn published(copy: &WikiCopy, id: u64) -> Option<Arc<Text>> {
    let text = copy.read(|store| store.text(id)).ok()??;
    text.map(Arc::new)
}

/// Runs this, unless the copy has a newer text of this editor.
fn keep<T>(
    keeping: &Mutex<Keeping>,
    (number, last): (u64, u64),
    letters: Letters,
    store: &mut Store,
    act: impl FnOnce(&mut Writing, &mut Store, &Text) -> Result<T, StoreError>,
) -> Result<Option<(Text, T)>, StoreError> {
    let mut keeping = keeping.lock().unwrap_or_else(PoisonError::into_inner);
    if number < keeping.last {
        return Ok(None);
    }
    let text = letters.text();
    let done = act(&mut keeping.writing, store, &text)?;
    keeping.last = last;
    Ok(Some((text, done)))
}

/// A live doc that Confluence has or gets, and not one that is only here.
fn is_live(page: &PageView) -> bool {
    let content = page.about.as_ref().map(|it| &it.content);
    page.first.is_none() && content.is_some_and(|it| it.live)
}

/// Stores what someone wrote. In a live doc, with `goes`, it also goes to Confluence. The answer is
/// whether something of it waits for that.
fn saving(
    is_live: bool,
    goes: Option<Goes>,
) -> impl FnOnce(&mut Writing, &mut Store, &Text) -> Result<(Stored, bool), StoreError> + Send + 'static
{
    move |it, store, text| {
        let now = Utc::now();
        Ok(match is_live {
            true => {
                let (stored, saved) = it.save_live(store, text, goes, now)?;
                (stored, saved == Ok(true))
            }
            false => (it.store(store, text, now)?, false),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Then {
    Stay,
    Leave,
}

struct Answer<T> {
    sent: u64,
    number: u64,
    done: Option<Result<Option<(Text, T)>, StoreError>>,
}

/// As Markdown, or without its looks when it has something that Markdown doesn't.
pub fn as_words(text: &Text) -> String {
    format!("# {}\n\n{}", text.title, as_plain(&text.doc))
}

pub fn as_plain(doc: &Value) -> String {
    adf::to_markdown(doc).unwrap_or_else(|| adf::plain(doc))
}

fn words_for_lost(copy: &WikiCopy, page: u64, marks: &[String]) -> SharedString {
    let words = copy.read(|store| lost_words(store, page, marks));
    // The copy can have no comments yet.
    let words = words.ok().flatten();
    words.unwrap_or("A comment loses its place".into())
}

/// Whose comments these are.
pub fn lost_words(store: &Store, page: u64, marks: &[String]) -> Result<SharedString, StoreError> {
    let mut names: Vec<String> = Vec::new();
    for comment in store.comments(page)? {
        let is_one = comment.about.is_some_and(|it| marks.contains(&it.mark));
        let by = comment.by.filter(|_| is_one);
        let name = by.map(|id| store.person(&id)).transpose()?.flatten();
        names.extend(name.filter(|it| !names.contains(it)));
    }
    Ok(match (&names[..], marks.len()) {
        ([one], 1) => format!("The comment of {one} loses its place"),
        ([one], _) => format!("Comments of {one} lose their place"),
        ([one, other], _) => format!("Comments of {one} and {other} lose their place"),
        (_, 1) => "A comment loses its place".into(),
        (_, count) => format!("{count} comments lose their place"),
    }
    .into())
}

/// What to say when someone wants to edit it.
pub fn why_not(why: CantEdit) -> &'static str {
    match why {
        CantEdit::NoText => "This has no text to edit",
        CantEdit::NotHere => "Jirst doesn't have the text of this page yet",
        CantEdit::TooLarge => {
            "This page is too large to edit in Jirst. You can edit it in the browser"
        }
        CantEdit::ReadOnly => "You can read this page, but not edit it",
        CantEdit::Archived => "This page is archived. Restore it in the browser to edit it",
        CantEdit::Trashed => "This page is in the trash. Restore it from there to edit it",
    }
}

/// How many blocks of the reading view each part of a document has.
pub(super) fn counts(content: &[Value]) -> impl Iterator<Item = usize> + '_ {
    let one = |it: &Value| serde_json::json!({"type": "doc", "content": [it]});
    content.iter().map(move |it| adf::read(&one(it)).len())
}

pub(super) fn content(doc: &Value) -> &[Value] {
    doc["content"].as_array().map_or(&[], Vec::as_slice)
}

/// Which part of a document a block of the reading view is from.
fn part_at(doc: &Value, mut block: usize) -> usize {
    let part = counts(content(doc)).position(|count| {
        let is_in = block < count;
        block = block.saturating_sub(count);
        is_in
    });
    // Below the text.
    part.unwrap_or(content(doc).len().saturating_sub(1))
}

/// Where a part of one version is in another one: the nearest that is the same, or else the same
/// number.
fn same_part(from: &Value, at: usize, to: &Value) -> usize {
    let (from, to) = (content(from), content(to));
    let Some(it) = from.get(at) else { return at };
    let same = to.iter().enumerate().filter(|(_, other)| *other == it);
    same.map(|(index, _)| index)
        .min_by_key(|index| index.abs_diff(at))
        .unwrap_or(at)
}

impl PageView {
    /// Opens the editor on the place where someone reads.
    pub fn start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.only_read.borrow_mut().remove(&self.id);
        self.open_editor(false, window, cx);
    }

    /// "Go on editing" in the line about a draft. For a live doc it says that everyone sees it then.
    pub fn go_on_with_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_edit(window, cx);
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |it, cx| it.sends(cx));
        }
    }

    /// A live doc opens for editing by itself, unless someone chose to only read it, or came for
    /// something that is only there while reading.
    pub(super) fn edit_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = is_live(self) && self.place == Where::Main && self.is_plain();
        if !is_there
            || self.editor.is_some()
            // Something here waits for this person, and it can be older than the live doc.
            || self.draft.is_some()
            || self.only_read.borrow().contains(&self.id)
            || self.other_editor(cx).is_some()
        {
            return;
        }
        let id = self.id;
        let can = self.copy.read(|store| store.can_edit(id));
        if matches!(can, Ok(Some(Ok(())))) {
            self.open_editor(true, window, cx);
        }
    }

    /// Until someone goes into a live doc that opened by itself, the keys scroll it.
    pub(super) fn press_at_rest(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_ref().filter(|it| it.read(cx).is_resting) else {
            return;
        };
        if !self.root.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let (screens, more) = match event.keystroke.key.as_str() {
            "down" => (0., px(40.)),
            "up" => (0., px(-40.)),
            "pagedown" | "space" => (0.9, px(0.)),
            "pageup" => (-0.9, px(0.)),
            // More than any text has.
            "end" => (1e6, px(0.)),
            "home" => (-1e6, px(0.)),
            _ => return,
        };
        let text = editor.read(cx).text.clone();
        text.update(cx, |it, cx| it.scroll_by(screens, more, cx));
        cx.stop_propagation();
    }

    fn open_editor(&mut self, is_by_itself: bool, window: &mut Window, cx: &mut Context<Self>) {
        let had_keyboard = self.has_keyboard(window, cx) || window.focused(cx).is_none();
        if let Some(editor) = self.editor.clone() {
            return editor.update(cx, |it, cx| {
                it.is_resting = false;
                it.show_editor(window, cx);
                it.focus(cx).focus(window, cx);
            });
        }
        // One text has one editor.
        if let Some((other, editor)) = self.other_editor(cx) {
            if !editor.update(cx, |it, cx| it.save_now(cx)) {
                let why =
                    "This page is open in another editor, and Jirst can't store that text now";
                return self.say(why, cx);
            }
            other.update(cx, |other, cx| {
                other.editor = None;
                other.read(cx);
            });
        }
        // An editor that closed before can have more than the copy.
        if !self.copy.store_late(self.id) {
            return self.say(LATE, cx);
        }
        let id = self.id;
        let opened = self.copy.read(|store| {
            Ok(match store.can_edit(id)? {
                Err(why) => Err(why),
                Ok(()) => Writing::open(store, id)?.ok_or(CantEdit::NotHere),
            })
        });
        let opened = match opened {
            Ok(Some(Ok(opened))) => opened,
            Ok(Some(Err(why))) => return self.say(why_not(why), cx),
            Ok(None) => return self.say(why_not(CantEdit::NotHere), cx),
            Err(_) => return self.say("Jirst can't read its copy of this page", cx),
        };
        self.leave_history(cx);
        let place = self.place_in(&opened.1.text.doc, cx);
        let (reader, room) = (self.reader.read(cx).list().clone(), self.width.get());
        let this = cx.weak_entity();
        let editor = cx.new(|cx| EditPage::new(self, this, opened, window, cx));
        // The header keeps its height, less that of the buttons that come above it.
        let head = reader
            .bounds_for_item(1)
            .map(|it| it.top() - reader.viewport_bounds().top());
        let content = self.about.as_ref().map(|it| &it.content);
        let has_cover = content.is_some_and(|it| {
            let extras = it.extras.as_ref();
            extras.is_some_and(|it| it.cover.is_some())
        });
        let has_note = self.draft.is_some()
            || !self.remarks.is_empty()
            || !self.refused.is_empty()
            || has_cover;
        let tools = editor.read(cx).text.read(cx).tools_height();
        let least = head.map_or(px(0.), |it| (it - tools).max(px(0.)));
        let (text, title) = {
            let it = editor.read(cx);
            (it.text.clone(), it.title.clone())
        };
        let (this, title_focus) = (editor.downgrade(), title.focus_handle(cx));
        text.update(cx, |text, cx| {
            text.set_room(reader.viewport_bounds().size.width.min(room));
            let above = move |_: &mut Window, cx: &mut App| {
                // The letters of the title stay where they were.
                let title = div().mx(px(-7.)).mt(px(-4.)).child(title.clone());
                let editor = this.upgrade();
                let editor = editor.as_ref().map(|it| it.read(cx));
                // Below the title of other pages is room already, where the page says who wrote it.
                let is_new = editor.is_some_and(|it| it.first.is_some());
                let head = v_flex().pt_3().pb_4().min_h(least);
                // The room of a note or a header picture stays above it.
                let head = head.when(has_note, |it| it.justify_end());
                let problem = editor.and_then(|it| it.problem.clone());
                let problem = problem.map(|it| edit_bar::title_problem(it, cx));
                let head = head.child(title);
                // Nothing moves when it comes, which can be while someone types.
                let head = match is_new {
                    true => head.pb_0().child(div().min_h_7().children(problem)),
                    false => head.children(problem),
                };
                head.into_any_element()
            };
            text.set_above(Rc::new(above), title_focus);
            if let Some((part, top)) = place {
                text.put(part, top, cx);
                text.stand_at(part, cx);
            }
        });
        let doc = editor.read(cx).known.doc.clone();
        self.macros.set_text(Some(&doc), cx);
        if editor.read(cx).first.is_some() {
            // Which one a button asked for is for the main window to say, which can be busy now.
            let shell = self.shell.clone();
            editor.update(cx, |_, cx| {
                cx.defer_in(window, move |this, window, cx| {
                    let starts = shell.update(cx, |shell, _| shell.wiki.templates.takes(this.id));
                    let starts = starts.ok().flatten();
                    if starts.is_some() || this.text.read(cx).is_empty() {
                        let is_by_itself = starts.is_none();
                        this.show_templates(starts, is_by_itself, window, cx);
                    }
                });
            });
        }
        match is_by_itself {
            true => {
                editor.update(cx, |it, _| it.is_resting = true);
                self.editor = Some(editor);
                // What someone types elsewhere stays there.
                if had_keyboard {
                    self.focus(cx).focus(window, cx);
                }
            }
            false => {
                editor.read(cx).focus(cx).focus(window, cx);
                self.editor = Some(editor);
            }
        }
        cx.notify();
    }

    /// The same page can be open beside this one, with an editor.
    fn other_editor(&self, cx: &Context<Self>) -> Option<(Entity<PageView>, Entity<EditPage>)> {
        let all = self.shell()?.read(cx).wiki_pages().into_iter();
        let mut others = all.filter(|it| it.entity_id() != cx.entity_id());
        others.find_map(|it| {
            let page = it.read(cx);
            let editor = page.editor.clone().filter(|_| page.id == self.id)?;
            Some((it, editor))
        })
    }

    /// The first part of the text in view, as its number in this document, and where its top is in
    /// the window.
    fn place_in(&self, doc: &Value, cx: &App) -> Option<(usize, Pixels)> {
        let shown = &self.text.as_ref()?.doc;
        let (row, top) = first_in_view(self.reader.read(cx).list(), 1)?;
        Some((same_part(shown, part_at(shown, row - 1), doc), top))
    }

    /// Brings a row of the text to the top, where 0 is what is above it. Also in an open editor.
    pub(super) fn go_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let place = gpui_kit::ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        };
        self.go_to_place(place, cx);
        let (Some(editor), Some(shown)) = (&self.editor, &self.text) else {
            return;
        };
        let editor = editor.read(cx);
        let part = row
            .checked_sub(1)
            .map(|block| same_part(&shown.doc, part_at(&shown.doc, block), &editor.known.doc));
        editor.text.clone().update(cx, |text, cx| match part {
            Some(part) => text.bring_to_top(part, cx),
            None => text.go_to_top(cx),
        });
    }

    /// The editor is done, and stored what it had. Reading goes on in the same place.
    pub fn leave_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        let had_keyboard = editor.read(cx).has_keyboard(window, cx) || window.focused(cx).is_none();
        let (place, doc, is_at_top) = {
            let editor = editor.read(cx);
            let text = editor.text.read(cx);
            (text.place(), editor.known.doc.clone(), text.is_at_top())
        };
        self.macros_of_page(cx);
        self.is_own = true;
        self.read(cx);
        self.is_own = false;
        if is_at_top {
            // What stands above the title now is in view.
            self.go_to_place(gpui_kit::ListOffset::default(), cx);
        } else if let (Some((part, top)), Some(text)) = (place, &self.text) {
            let part = same_part(&doc, part, &text.doc);
            let row = 1 + counts(content(&text.doc)).take(part).sum::<usize>();
            let list = self.reader.read(cx).list().clone();
            come_closer(Bring::new(&list, row, top), list, window);
        }
        // Someone can have asked for this in another view of the page.
        let me = cx.entity_id();
        let pages = self.shell().map(|it| it.read(cx).wiki_pages());
        let mut others = pages.into_iter().flatten();
        let is_elsewhere =
            others.any(|it| it.entity_id() != me && it.read(cx).has_keyboard(window, cx));
        if had_keyboard || !window.has_active_dialog(cx) && !is_elsewhere {
            self.focus(cx).focus(window, cx);
        }
        // The same page can be open beside this one.
        let id = self.id;
        let then = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.read_page_again(id, cx);
            shell.docs_after_editor(cx);
        };
        self.shell_later(then, cx);
        cx.notify();
    }

    /// The copy has another text than the editor, or none. It isn't stored any more.
    pub fn end_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() {
            editor.update(cx, |it, _| it.ends());
            self.macros_of_page(cx);
            self.shell_later(|shell, cx| shell.docs_after_editor(cx), cx);
        }
        self.read(cx);
    }

    /// Opens the editor and asks what there is to ask before it is published: where a new page
    /// goes, or what someone changed.
    pub fn publish_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_edit(window, cx);
        if let Some(editor) = self.editor.clone() {
            // The page is busy with this one.
            window.defer(cx, move |window, cx| {
                editor.update(cx, |it, cx| it.ask_comment(window, cx));
            });
        }
    }

    /// Says so, with ten seconds to take it back.
    pub fn discarded(&mut self, gone: Vec<Layer>, cx: &mut Context<Self>) {
        self.read(cx);
        let (id, copy) = (self.id, self.copy.clone());
        self.shell_later(move |shell, cx| shell.say_discarded(id, copy, gone, cx), cx);
    }

    /// "Discard" of a draft that isn't open.
    pub fn discard_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.first.is_some() {
            let id = self.id;
            return self.shell_later(move |shell, cx| shell.delete_new_draft(id, cx), cx);
        }
        // The button that had it goes away.
        self.focus(cx).focus(window, cx);
        // An open editor would store it again.
        if let Some((_, editor)) = self.other_editor(cx) {
            return editor.update(cx, |it, cx| it.discard(window, cx));
        }
        let id = self.id;
        self.shell_later(move |shell, cx| shell.discard_changes(id, cx), cx);
    }

    /// Who can be mentioned. First those of the page.
    pub(super) fn people(&self, cx: &App) -> Option<Mentionable> {
        let content = &self.about.as_ref()?.content;
        let ids = [&content.owner, &content.made_by, &content.changed_by];
        let about = self.about.as_ref()?;
        let names = [&about.owner, &about.made_by, &about.changed_by];
        let mut known: Vec<Person> = Vec::new();
        for (id, name) in ids.into_iter().zip(names) {
            if let (Some(id), Some(name)) = (id, name)
                && !known.iter().any(|it| it.id == *id)
            {
                known.push(Person {
                    id: id.clone(),
                    name: name.to_string(),
                    email: None,
                });
            }
        }
        let questions = self.shell()?.read(cx).editing.questions.clone();
        Some(Mentionable {
            known: known.into(),
            find: Arc::new(move |typed| {
                let questions = questions.as_ref().ok_or(ApiError::Offline)?;
                questions.people_on_site(typed)
            }),
        })
    }
}

/// Tries that from time to time. After that it waits until someone opens the page.
fn try_later(id: u64, act: StoreLate, copy: &WikiCopy, shell: &WeakEntity<Shell>, cx: &App) {
    let (late, shell) = (copy.clone(), shell.clone());
    let trying = cx.spawn(async move |cx| {
        for _ in 0..MOST_TRIES {
            cx.background_executor().timer(AGAIN).await;
            let is_done = shell.update(cx, |shell, cx| {
                let is_done = late.store_late(id);
                if is_done {
                    shell.read_page_again(id, cx);
                }
                is_done
            });
            // Nothing after this: a window that is gone stored it already.
            if is_done.unwrap_or(true) {
                return;
            }
        }
        let _ = shell.update(cx, |shell, cx| shell.say(LATE.into(), cx));
    });
    copy.keep_late(id, act, trying);
}

fn come_closer(bring: Bring, list: gpui_kit::ListState, window: &Window) {
    window.on_next_frame(move |window, _| {
        if let Some(bring) = bring.next(&list) {
            window.refresh();
            come_closer(bring, list, window);
        }
    });
}

impl Shell {
    /// What someone was still typing in Confluence.
    pub(crate) fn save_open_pages(&self, cx: &mut App) {
        self.wiki.copy.store_all_late();
        self.wiki.halves.update(cx, |it, _| it.store_now());
        for template in self.screens.all::<TemplateEdit>() {
            template.update(cx, |it, cx| _ = it.store_now(cx));
        }
        for page in self.wiki_pages() {
            if let Some(editor) = page.read(cx).editor.clone() {
                editor.update(cx, |it, cx| _ = it.save_now(cx));
            }
            let database = page.read(cx).database.clone();
            let change = database.and_then(|it| it.update(cx, |it, cx| it.take_change(cx)));
            if let Some((id, change)) = change {
                // There is no window left to say that it failed.
                let write = |store: &mut Store| store.change_entries(id, &[change], Utc::now());
                let _ = self.wiki.copy.write_now(write);
            }
        }
    }

    fn edit_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.read_page(window, cx) else {
            return cx.propagate();
        };
        // The page asks the shell for the others.
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| page.start_edit(window, cx));
        });
    }

    /// The page that someone is writing. One that only opened by itself doesn't count.
    pub(crate) fn page_in_editor(&self, cx: &App) -> Option<u64> {
        let page = self.open_page()?.read(cx);
        let editor = page.editor.as_ref()?.read(cx);
        (!editor.is_resting).then_some(page.id)
    }

    /// Opens the page with its editor, as soon as the copy has its text.
    pub(crate) fn edit_content(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.open_content(id, None, links::How::Here, Where::Main, window, cx);
        if let Some(page) = self.open_page().filter(|it| it.read(cx).id == id) {
            page.update(cx, |page, cx| {
                page.edits_soon = true;
                cx.notify();
            });
        }
    }

    /// For a key that only does something in an open editor.
    pub(super) fn in_editor(
        &mut self,
        act: impl FnOnce(&mut EditPage, &mut Window, &mut Context<EditPage>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.read_page(window, cx);
        let Some(editor) = page.and_then(|it| it.read(cx).editor.clone()) else {
            return cx.propagate();
        };
        window.defer(cx, move |window, cx| {
            editor.update(cx, |it, cx| act(it, window, cx));
        });
    }

    /// Between editing a live doc and only reading it.
    fn turn_only_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.read_page(window, cx);
        let Some(page) = page.filter(|it| is_live(it.read(cx))) else {
            return cx.propagate();
        };
        window.defer(cx, move |window, cx| {
            let editor = page.read(cx).editor.clone();
            match editor {
                Some(editor) => editor.update(cx, |it, cx| it.close(window, cx)),
                None => page.update(cx, |page, cx| page.start_edit(window, cx)),
            }
        });
    }

    /// Sync looks when the next edit has to go.
    fn look_at_wiki_edits(&self) {
        if let Some(sync) = self.sync.as_ref().and_then(|it| it.wiki()) {
            sync.look(WikiCommand::Send);
        }
    }

    /// What was changed in the copy can go to Confluence. The lists show it at once, also
    /// without a connection.
    pub(super) fn send_wiki_edits(&mut self, cx: &mut Context<Self>) {
        self.tell_lists(&WikiEvent::Edits, cx);
        self.read_wiki_edits(cx);
        self.look_at_wiki_edits();
    }

    /// Of a page without an open editor.
    pub(super) fn discard_changes(&mut self, id: u64, cx: &mut Context<Self>) {
        let (copy, shell) = (self.wiki.copy.clone(), cx.weak_entity());
        // Nor may what an editor couldn't store come after it.
        let late = copy.drop_late(id);
        let discarding = copy.write(move |store| store.discard(id), cx);
        cx.spawn(async move |this, cx| {
            let gone = discarding.await;
            if let (Some(late), false) = (late, matches!(gone, Some(Ok(_)))) {
                cx.update(|cx| try_later(id, late, &copy, &shell, cx));
            }
            let _ = this.update(cx, |shell, cx| match gone {
                Some(Ok(gone)) => {
                    shell.read_page_again(id, cx);
                    shell.show_drafts(cx);
                    shell.say_discarded(id, copy, gone, cx);
                }
                _ => shell.say(NOT_NOW.into(), cx),
            });
        })
        .detach();
    }

    fn say_discarded(&mut self, id: u64, copy: WikiCopy, gone: Vec<Layer>, cx: &mut Context<Self>) {
        if gone.is_empty() {
            return;
        }
        let gone = Rc::new(gone);
        let undo = move |_: &mut Shell, cx: &mut Context<Shell>| {
            let gone = Vec::clone(&gone);
            let putting = copy.write(move |store| store.put_back(id, gone), cx);
            cx.spawn(async move |shell, cx| {
                let done = putting.await;
                let _ = shell.update(cx, |shell, cx| {
                    match done {
                        Some(Ok(true)) => {}
                        Some(Ok(false)) => shell.say("There is a newer draft by now".into(), cx),
                        _ => shell.say("Jirst can't change its copy now".into(), cx),
                    }
                    shell.read_page_again(id, cx);
                    shell.show_drafts(cx);
                });
            })
            .detach();
        };
        self.say_with_undo_for(
            (TO_UNDO, id),
            "undo-discard",
            "Discarded your changes".into(),
            undo,
            cx,
        );
    }

    pub(super) fn read_page_again(&self, id: u64, cx: &mut Context<Self>) {
        for page in self.wiki_pages() {
            if page.read(cx).id == id {
                page.update(cx, |page, cx| page.read(cx));
            }
        }
    }
}

/// What the palette can do with the page that someone reads or edits.
pub fn commands(shell: &Shell, cx: &App) -> Vec<palette::Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    let is_edited = pages.iter().any(|it| it.read(cx).editor.is_some());
    let can_edit = pages.iter().any(|it| it.read(cx).offers_edit());
    type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);
    let mut all: Vec<(&str, IconName, Option<&'static str>, Act)> = Vec::new();
    if can_edit {
        all.push((
            "Edit this page",
            IconName::Pencil,
            Some("Edit the page"),
            Shell::edit_page,
        ));
    }
    let is_live = |it: &Entity<PageView>| is_live(it.read(cx));
    if pages.iter().any(is_live) {
        all.push((
            match is_edited {
                true => "Only read this live doc",
                false => "Edit this live doc again",
            },
            match is_edited {
                true => IconName::BookOpen,
                false => IconName::Pencil,
            },
            Some(ONLY_READ),
            Shell::turn_only_read,
        ));
    }
    if is_edited {
        all.push((
            "Find and replace in this page",
            IconName::Search,
            None,
            |shell, window, cx| {
                shell.in_editor(
                    |it, window, cx| {
                        it.show_editor(window, cx);
                        it.text.update(cx, |it, cx| it.open_find(window, cx));
                    },
                    window,
                    cx,
                );
            },
        ));
        // Of the page that the command is about.
        let read = shell.wiki.palette_page.get();
        let edited = |it: &&Entity<PageView>| it.read(cx).editor.is_some();
        let mut edited = pages.iter().filter(edited);
        let page = edited.clone().find(|it| Some(it.read(cx).id) == read);
        let editor = page
            .or_else(|| edited.next())
            .and_then(|it| it.read(cx).editor.as_ref());
        let is_unpinned = editor.is_some_and(|it| it.read(cx).text.read(cx).is_unpinned());
        all.push((
            match is_unpinned {
                true => "Keep the buttons above the text of a page",
                false => "Show the buttons of a page only at selected words",
            },
            IconName::Pin,
            None,
            |shell, window, cx| {
                shell.in_editor(
                    |it, window, cx| it.text.update(cx, |it, cx| it.turn_pin(window, cx)),
                    window,
                    cx,
                );
            },
        ));
    }
    if is_edited && pages.iter().any(is_live) {
        all.push((
            "Save this live doc now",
            IconName::Upload,
            Some("Publish"),
            |shell, window, cx| {
                shell.in_editor(
                    |it, window, cx| it.publish(How::default(), window, cx),
                    window,
                    cx,
                );
            },
        ));
    } else if is_edited {
        all.push((
            "Publish this page",
            IconName::Upload,
            Some("Publish"),
            |shell, window, cx| {
                shell.in_editor(
                    |it, window, cx| it.publish(How::default(), window, cx),
                    window,
                    cx,
                );
            },
        ));
        all.push((
            "Publish this page with a comment",
            IconName::Upload,
            Some("Publish with a comment"),
            |shell, window, cx| {
                shell.in_editor(EditPage::ask_comment, window, cx);
            },
        ));
        all.push((
            "Insert a macro",
            IconName::Puzzle,
            None,
            |shell, window, cx| {
                shell.in_editor(
                    |it, window, cx| {
                        it.show_editor(window, cx);
                        it.text.update(cx, |it, cx| it.open_macros(window, cx));
                    },
                    window,
                    cx,
                );
            },
        ));
        all.push((
            "Set up this macro",
            IconName::Settings2,
            None,
            |shell, window, cx| {
                shell.in_editor(EditPage::set_up_here, window, cx);
            },
        ));
        all.push((
            "Preview this page",
            IconName::Eye,
            None,
            |shell, window, cx| {
                shell.in_editor(EditPage::show_preview, window, cx);
            },
        ));
        all.push((
            "See your changes to this page",
            IconName::GitCompare,
            None,
            |shell, window, cx| {
                shell.in_editor(EditPage::show_my_changes, window, cx);
            },
        ));
        all.push((
            "Close the editor and keep the draft",
            IconName::X,
            None,
            |shell, window, cx| {
                shell.in_editor(EditPage::close, window, cx);
            },
        ));
    }
    // One that is only here is deleted, see `drafts::commands`.
    if is_edited
        && !pages
            .iter()
            .any(|it| is_live(it) || it.read(cx).first.is_some())
    {
        all.push((
            "Discard changes to this page",
            IconName::Trash,
            None,
            |shell, window, cx| {
                shell.in_editor(EditPage::ask_discard, window, cx);
            },
        ));
    }
    let commands = all
        .into_iter()
        .map(|(name, icon, key, run)| palette::Command {
            name: name.into(),
            icon,
            keys: key.and_then(|key| shortcuts::keys_named(key, true)),
            run,
        });
    commands.collect()
}

impl Render for EditPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = edit_bar::lines(self, window, cx);
        let body = match &self.shows {
            Shows::Editor => self.text.clone().into_any_element(),
            Shows::Changes(it) => it.clone().into_any_element(),
            Shows::Preview(reader) => {
                let around = self.page.upgrade().map(|it| it.read(cx).around.clone());
                let title = Some(self.title.read(cx).line().to_string());
                let text = RichText::page("page-preview", reader, around.unwrap_or_default(), cx);
                let text = text.above(edit_bar::above_preview(title)).width(self.width);
                text.into_any_element()
            }
        };
        let (room, beside) = (self.room.clone(), self.room.get() >= BESIDE);
        let line = cx.roles().line;
        // One that nobody asked for doesn't take room from the text.
        let templates = self.templates.as_ref();
        let templates = templates
            .filter(|it| matches!(self.shows, Shows::Editor) && (beside || !it.is_by_itself));
        let form = self.form.as_ref().map(|it| it.0.clone().into_any_element());
        let form = form.or_else(|| Some(templates?.list.clone().into_any_element()));
        let form = form.map(|form| {
            let form = div().flex_none().border_color(line).child(form);
            match beside {
                true => form.w(macro_form::WIDTH).h_full().border_l_1(),
                // The macro still shows above it.
                false => form.w_full().h(relative(0.5)).border_t_1(),
            }
        });
        let body = div().flex_1().min_w_0().min_h_0().child(body);
        v_flex()
            .id("edit-page")
            .role(Role::Group)
            .aria_label("Editor")
            .test_support()
            .relative()
            .size_full()
            // In the title Enter gives the same event, so the key itself is asked.
            .capture_action(cx.listener(|this, Do(command), window, cx| {
                if *command == Command::Save {
                    cx.stop_propagation();
                    this.publish(How::default(), window, cx);
                }
            }))
            .when(!matches!(self.shows, Shows::Editor), |it| {
                it.key_context(shortcuts::HISTORY).on_key_down(cx.listener(
                    |this, event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.key == "escape" && !key.modifiers.modified() {
                            this.show_editor(window, cx);
                            cx.stop_propagation();
                        }
                    },
                ))
            })
            .on_prepaint(move |bounds, window, _| {
                let is_beside = |it: Pixels| it >= BESIDE;
                if is_beside(room.replace(bounds.size.width)) != is_beside(bounds.size.width) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .child(match beside {
                true => h_flex()
                    .size_full()
                    .items_stretch()
                    .child(body)
                    .children(form),
                false => v_flex().size_full().child(body).children(form),
            })
            .children(lines)
    }
}
