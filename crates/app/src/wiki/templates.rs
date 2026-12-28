//! Templates to start a page from: next to a new page, and as a screen to look after them. What a
//! template asks is in [`super::template_form`], and changing one in [`super::template_edit`].

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{Local, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, Pixels, Render, Role, ScrollStrategy, SharedString, Subscription,
    Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        spinner::Spinner,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf::{self, Block},
    search::fold,
    wiki::{
        Asked, Space, WikiAsk,
        calls::templates::may_change_site,
        edits::{
            MakeAs, Spot,
            templates::{self as edits, Saved, TemplateDraft},
        },
        macros::NoResult,
        templates::{self as core, From, Template},
    },
};
use serde_json::Value;

use super::{
    copy::{Away, WikiCopy},
    links::with_shell,
    screens::WikiScreen,
    space::top_row,
    template_form::{Answered, TemplateForm},
};
use crate::{
    edit::comment::confirm,
    editor::templates as blocks,
    palette::Command,
    panel::rich_text::RichText,
    releases::row_after,
    screens::Screen,
    shell::Shell,
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{Note, enter_bar, name, notes_below, star, stay_in_view},
};

const ROW: Pixels = px(44.);
/// How long the cursor rests on a template before Confluence is asked how it looks.
const REST: Duration = Duration::from_millis(300);
/// The lists aren't asked again for each new page within this time.
const FRESH: Duration = Duration::from_secs(600);
const ONLY_BLOCKS: &str = "On this computer. It goes in at the cursor";

/// What only Confluence can do with templates. All of it runs on another thread. Tests of the
/// screens answer it themselves.
pub trait AskTemplates: Send + Sync {
    /// Asks for the lists again. `space` is its id and key.
    fn refresh(&self, space: Option<(u64, String)>, copy: &mut Away) -> Result<(), NoResult>;
    /// One that isn't in the lists, by its id.
    fn one(&self, id: &str, copy: &mut Away) -> Result<Template, NoResult>;
    fn body(&self, template: &Template, copy: &mut Away) -> Result<Value, NoResult>;
    fn may_change_site(&self) -> Result<bool, Asked>;
    fn edit(&self, id: &str, copy: &mut Away) -> Result<i64, NoResult>;
    fn save(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult>;
    fn put_old_back(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult>;
    fn delete(&self, template: &Template, copy: &mut Away) -> Result<(), NoResult>;
}

impl AskTemplates for WikiAsk {
    fn refresh(&self, space: Option<(u64, String)>, copy: &mut Away) -> Result<(), NoResult> {
        let space = space.as_ref().map(|(id, key)| (*id, &**key));
        core::refresh(self, space, copy, Utc::now())
    }

    fn one(&self, id: &str, copy: &mut Away) -> Result<Template, NoResult> {
        core::one(self, id, copy)
    }

    fn body(&self, template: &Template, copy: &mut Away) -> Result<Value, NoResult> {
        core::body(self, template, copy)
    }

    fn may_change_site(&self) -> Result<bool, Asked> {
        self.ask(may_change_site)
    }

    fn edit(&self, id: &str, copy: &mut Away) -> Result<i64, NoResult> {
        edits::edit(self, id, copy)
    }

    fn save(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult> {
        edits::save(self, draft, copy, Utc::now())
    }

    fn put_old_back(&self, draft: i64, copy: &mut Away) -> Result<Saved, NoResult> {
        edits::put_old_back(self, draft, copy, Utc::now())
    }

    fn delete(&self, template: &Template, copy: &mut Away) -> Result<(), NoResult> {
        edits::delete(self, template, copy)
    }
}

/// What the main window keeps.
#[derive(Default)]
pub struct Common {
    /// Answers in the place of Confluence, in tests.
    pub ask: Option<Arc<dyn AskTemplates>>,
    /// When the lists of a space came last.
    came: HashMap<Option<u64>, Instant>,
    /// A new page that a template was chosen for before it opened, and that template.
    pub starts: Option<(u64, String)>,
}

impl Common {
    /// The template that this page starts from. Once.
    pub fn takes(&mut self, page: u64) -> Option<String> {
        Some(self.starts.take_if(|it| it.0 == page)?.1)
    }
}

/// Why something didn't work, in words for the screen.
pub fn why_not(why: &NoResult) -> SharedString {
    match why {
        NoResult::Asked(Asked::Refused { messages, .. }) if !messages.is_empty() => {
            format!("Confluence says: {}", messages.join(" ")).into()
        }
        NoResult::Asked(Asked::Offline) => "There is no connection to Confluence now.".into(),
        NoResult::Asked(Asked::Gone) => "It is gone, or you can't see it any more.".into(),
        NoResult::Asked(Asked::NotAllowed) => {
            "Only administrators of the space, or of the site, can change this.".into()
        }
        NoResult::Asked(Asked::Unexpected(_)) => {
            "Confluence gave an answer that Jirst can't use.".into()
        }
        why => why.to_string().into(),
    }
}

/// Where the list is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Next to a page that someone writes.
    Beside,
    /// A screen of its own, to look after them.
    Screen,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Only {
    All,
    Starred,
    Space,
    Site,
    Confluence,
    Blocks,
}

impl Only {
    const ALL: [Only; 6] = [
        Only::All,
        Only::Starred,
        Only::Space,
        Only::Site,
        Only::Confluence,
        Only::Blocks,
    ];

    fn name(self) -> &'static str {
        match self {
            Only::All => "All templates",
            Only::Starred => "Starred",
            Only::Space => "This space",
            Only::Site => "Whole site",
            Only::Confluence => "From Confluence",
            Only::Blocks => "Your blocks",
        }
    }
}

enum Holds {
    Template(Box<Template>),
    /// A piece of text on this computer.
    Block(Value),
}

struct One {
    /// Of a block, its place in the list.
    id: String,
    name: SharedString,
    about: SharedString,
    kind: Only,
    /// To search in.
    words: String,
    holds: Holds,
}

impl One {
    fn storage(&self) -> Option<&str> {
        match &self.holds {
            Holds::Template(it) => Some(&it.storage),
            Holds::Block(_) => None,
        }
    }
}

/// How the chosen one looks.
struct Look {
    id: String,
    body: Option<Result<Value, SharedString>>,
    blocks: Rc<[Block]>,
    /// "Use template" was pressed before the text was there.
    is_wanted: bool,
}

/// The text for the page.
#[derive(Clone)]
pub struct Fill {
    pub doc: Value,
    pub labels: Vec<String>,
    /// It goes in at the cursor, instead of in the place of everything.
    pub is_block: bool,
}

pub enum Said {
    Fill(Fill),
    /// "Close" was pressed.
    Close,
}

pub struct Templates {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    place: Place,
    space: Option<Space>,
    /// `None` until Confluence said it.
    may_site: Option<bool>,
    all: Vec<One>,
    starred: HashSet<String>,
    /// Some never came, so nobody can say that there are no others.
    is_partial: bool,
    trouble: Option<SharedString>,
    asking: Option<Task<()>>,
    /// A template to start with as soon as it is there, by its id.
    starts: Option<String>,
    /// The one that a button started with, when the lists don't have it.
    extra: Option<Template>,
    search: Entity<InputState>,
    only: Only,
    shown: Vec<usize>,
    cursor: usize,
    look: Option<Look>,
    looking: Option<Task<()>>,
    form: Option<(Entity<TemplateForm>, Subscription)>,
    /// Of templates that aren't in Confluence like this.
    drafts: Vec<(i64, SharedString)>,
    focus: FocusHandle,
    /// All of it. Nothing gives it the keyboard.
    whole: FocusHandle,
    scroll: VirtualListScrollHandle,
    _typing: Subscription,
}

impl EventEmitter<Said> for Templates {}

impl Focusable for Templates {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.form {
            Some((form, _)) => form.focus_handle(cx),
            None => self.search.focus_handle(cx),
        }
    }
}

impl Templates {
    /// `starts`: the template to begin with, by its id.
    pub fn new(
        place: Place,
        space: Option<u64>,
        starts: Option<String>,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Templates> {
        let copy = shell.wiki.copy.clone();
        let (weak, ask) = (cx.weak_entity(), shell.ask_templates());
        let came = shell.wiki.templates.came.get(&space);
        let is_fresh = came.is_some_and(|it| it.elapsed() < FRESH);
        let space =
            space.and_then(|id| copy.read(|store| store.space(id)).ok().flatten().flatten());
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search templates"));
            let typing = cx.subscribe_in(
                &search,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change => {
                        this.cursor = 0;
                        this.sift(cx);
                    }
                    InputEvent::PressEnter { .. } => this.use_now(window, cx),
                    _ => {}
                },
            );
            let mut view = Templates {
                shell: weak,
                copy,
                place,
                space,
                may_site: None,
                all: Vec::new(),
                starred: HashSet::new(),
                is_partial: false,
                trouble: None,
                asking: None,
                starts,
                extra: None,
                search,
                only: Only::All,
                shown: Vec::new(),
                cursor: 0,
                look: None,
                looking: None,
                form: None,
                drafts: Vec::new(),
                focus: cx.focus_handle(),
                whole: cx.focus_handle(),
                scroll: VirtualListScrollHandle::new(),
                _typing: typing,
            };
            view.read(cx);
            if !is_fresh || view.is_partial || place == Place::Screen {
                view.ask_with(ask, cx);
            }
            view.start(window, cx);
            view
        })
    }

    /// Also in a menu or a button of it.
    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let form = self.form.as_ref();
        let form = form.is_some_and(|it| it.0.focus_handle(cx).contains_focused(window, cx));
        form || self.whole.contains_focused(window, cx)
    }

    pub fn space_id(&self) -> Option<u64> {
        self.space.as_ref().map(|it| it.id)
    }

    /// Another template to start with, for a list that is open already.
    pub fn starts_with(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.starts = Some(id);
        self.start(window, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.starts.clone() else {
            return;
        };
        let at = self.all.iter().position(|it| it.id == id);
        let Some(at) = at else {
            // Of another space, or made since the lists came.
            return self.ask_one(id, cx);
        };
        self.starts = None;
        self.only = Only::All;
        self.search
            .update(cx, |it, cx| it.set_value("", window, cx));
        self.sift(cx);
        self.cursor = self.shown.iter().position(|it| *it == at).unwrap_or(0);
        self.look_now(cx);
        self.use_now(window, cx);
    }

    /// Asks for the one to start with. That stays in `starts` when it doesn't come, so that "Try
    /// again" goes on with it.
    fn ask_one(&mut self, id: String, cx: &mut Context<Self>) {
        // The lists are on their way, and can have it.
        if self.asking.is_some() {
            return;
        }
        let (mut away, shell) = (self.copy.away(), self.shell.clone());
        self.asking = Some(cx.spawn(async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_templates());
            let asked = cx.background_spawn(async move {
                match ask.ok().flatten() {
                    Some(ask) => ask.one(&id, &mut away),
                    None => Err(Asked::Offline.into()),
                }
            });
            let done = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                match done {
                    Ok(template) => {
                        this.extra = Some(template);
                        this.read(cx);
                        this.start_soon(cx);
                    }
                    Err(NoResult::Asked(Asked::Gone)) => {
                        this.starts = None;
                        this.trouble = Some("That template is gone, or you can't see it.".into());
                    }
                    Err(why) => this.trouble = Some(why_not(&why)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// It needs the window for the form.
    fn start_soon(&self, cx: &mut Context<Self>) {
        let (this, shell) = (cx.weak_entity(), self.shell.clone());
        cx.defer(move |cx| {
            let Ok(window) = shell.read_with(cx, |shell, _| shell.window) else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.start(window, cx))
            });
        });
    }

    /// What the copy and this computer have.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let space = self.space_id();
        let read = self.copy.read(|store| {
            let mut drafts = Vec::new();
            for (id, it) in store.template_drafts()? {
                // One of a space that is gone has no list of its own, so every list shows it.
                let is_here = match it.space {
                    Some(of) => it.space == space || store.space(of)?.is_none(),
                    None => true,
                };
                if is_here && it.is_changed() {
                    drafts.push((id, name_of(&it)));
                }
            }
            Ok((
                store.templates(space)?,
                store.starred_templates()?,
                drafts,
                space.map(|id| store.space(id)).transpose()?.flatten(),
            ))
        });
        let chosen = self.chosen().map(|it| it.id.clone());
        let was = self.chosen().and_then(One::storage).map(String::from);
        match read {
            Ok(Some((kept, starred, drafts, now))) => {
                self.is_partial = kept.is_partial;
                self.starred = starred;
                self.drafts = drafts;
                // Its rights can have changed. One that is lost has none.
                self.space = now;
                self.all = kept.all.into_iter().map(one).collect();
            }
            // Nothing can be said about what there is.
            _ => {
                self.is_partial = true;
                self.all.retain(|it| it.kind == Only::Blocks);
            }
        }
        self.all.retain(|it| it.kind != Only::Blocks);
        if let Some(it) = &self.extra
            && !self.all.iter().any(|one| one.id == it.id)
        {
            let mut extra = one(it.clone());
            if matches!(&it.from, From::Space(id) if id.parse().ok() != space) {
                (extra.kind, extra.about) = (Only::All, "Another space".into());
            }
            self.all.push(extra);
        }
        if self.place == Place::Beside {
            let own = blocks::own(cx).unwrap_or_default();
            let every = own.iter().chain(blocks::from_jirst()).enumerate();
            self.all.extend(every.map(|(at, it)| One {
                id: format!("block {at}"),
                name: it.name.clone().into(),
                about: ONLY_BLOCKS.into(),
                kind: Only::Blocks,
                words: fold(&it.name),
                holds: Holds::Block(it.document.clone()),
            }));
        }
        self.sift(cx);
        // The cursor stays on what someone chose.
        let at = |id: String| self.shown.iter().position(|it| self.all[*it].id == id);
        if let Some(at) = chosen.and_then(at) {
            self.cursor = at;
        }
        // The same template can have another text by now.
        if self.chosen().and_then(One::storage) != was.as_deref() {
            self.look = None;
        }
        self.look_soon(cx);
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let (shell, this) = (self.shell.clone(), cx.weak_entity());
        // The main window can be busy with this now.
        cx.defer(move |cx| {
            let Some(shell) = shell.upgrade() else { return };
            let ask = shell.read(cx).ask_templates();
            let _ = this.update(cx, |this, cx| this.ask_with(ask, cx));
        });
    }

    fn ask_with(&mut self, ask: Option<Arc<dyn AskTemplates>>, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let mut away = self.copy.away();
        let space = self.space.as_ref().map(|it| (it.id, it.key.clone()));
        let (id, is_screen) = (self.space_id(), self.place == Place::Screen);
        let asked = cx.background_spawn(async move {
            let Some(ask) = ask else {
                return (Err(Asked::Offline.into()), None);
            };
            let done = ask.refresh(space, &mut away);
            // Only the screen has buttons for it.
            let may_site = is_screen.then(|| ask.may_change_site().ok()).flatten();
            (done, may_site)
        });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let (done, may_site) = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.may_site = may_site.or(this.may_site);
                this.trouble = done.as_ref().err().map(why_not);
                this.read(cx);
                if done.is_ok() {
                    let _ = this.shell.update(cx, |shell, _| {
                        shell.wiki.templates.came.insert(id, Instant::now());
                    });
                }
                this.start_soon(cx);
            });
        }));
        cx.notify();
    }

    /// Which of them show, in which order.
    fn sift(&mut self, cx: &mut Context<Self>) {
        let typed = fold(self.search.read(cx).value().trim());
        let words: Vec<&str> = typed.split_whitespace().collect();
        let fits = |it: &One| {
            let is_kind = match self.only {
                Only::All => true,
                Only::Starred => self.starred.contains(&it.id),
                only => it.kind == only,
            };
            is_kind && words.iter().all(|word| it.words.contains(word))
        };
        let all = self.all.iter().enumerate();
        let mut shown: Vec<usize> = all.filter(|(_, it)| fits(it)).map(|it| it.0).collect();
        // Those of the space first, as they are the most like what someone needs here.
        shown.sort_by_cached_key(|at| {
            let it = &self.all[*at];
            let starts = !typed.is_empty() && fold(&it.name).starts_with(&typed);
            let kind = Only::ALL.iter().position(|kind| *kind == it.kind);
            let has_star = self.starred.contains(&it.id);
            (Reverse(starts), Reverse(has_star), kind, fold(&it.name))
        });
        self.shown = shown;
        self.cursor = self.cursor.min(self.shown.len().saturating_sub(1));
        self.look_soon(cx);
        cx.notify();
    }

    fn chosen(&self) -> Option<&One> {
        self.all.get(*self.shown.get(self.cursor)?)
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        self.cursor = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.look_soon(cx);
        cx.notify();
    }

    // How the chosen one looks.

    fn is_looked_at(&self) -> bool {
        let chosen = self.chosen().map(|it| &it.id);
        self.look.as_ref().map(|it| &it.id) == chosen
    }

    fn look_soon(&mut self, cx: &mut Context<Self>) {
        if self.is_looked_at() {
            return;
        }
        (self.look, self.looking) = (None, None);
        // On this computer already.
        if let Some(Holds::Block(_)) = self.chosen().map(|it| &it.holds) {
            return self.look_now(cx);
        }
        self.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| this.look_now(cx));
        }));
    }

    fn look_now(&mut self, cx: &mut Context<Self>) {
        let Some(it) = self.chosen() else { return };
        if self.is_looked_at() {
            return;
        }
        let mut look = Look {
            id: it.id.clone(),
            body: None,
            blocks: Rc::default(),
            is_wanted: false,
        };
        let template = match &it.holds {
            Holds::Block(doc) => {
                look.blocks = adf::read(doc).into();
                look.body = Some(Ok(doc.clone()));
                self.look = Some(look);
                return cx.notify();
            }
            Holds::Template(template) => template.clone(),
        };
        self.look = Some(look);
        let (mut away, shell) = (self.copy.away(), self.shell.clone());
        self.looking = Some(cx.spawn(async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_templates());
            let wanted = template.clone();
            let made = cx.background_spawn(async move {
                match ask.ok().flatten() {
                    Some(ask) => ask.body(&wanted, &mut away),
                    None => Err(Asked::Offline.into()),
                }
            });
            let made = made.await;
            let window = shell.read_with(cx, |shell, _| shell.window);
            let Ok(window) = window else { return };
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.looked(&template, made, window, cx))
            });
        }));
        cx.notify();
    }

    /// Confluence made the text, or not.
    fn looked(
        &mut self,
        template: &Template,
        made: Result<Value, NoResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Someone looks at another one by now.
        let Some(look) = self.look.as_mut().filter(|it| it.id == template.id) else {
            return;
        };
        if let Ok(body) = &made {
            let shown = core::with_names(body, template, Local::now().date_naive());
            look.blocks = adf::read(&shown).into();
        }
        let is_wanted = std::mem::take(&mut look.is_wanted) && made.is_ok();
        look.body = Some(made.map_err(|why| why_not(&why)));
        if is_wanted {
            self.use_now(window, cx);
        }
        cx.notify();
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        self.look = None;
        self.look_now(cx);
    }

    // What someone does.

    /// Starts with the chosen one: asks for its answers first, when it has any.
    fn use_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another one that is still to come doesn't take over.
        self.starts = None;
        let Some(it) = self.chosen() else { return };
        if self.place == Place::Screen {
            let (id, space) = (it.id.clone(), self.space_id());
            return self.in_shell(
                move |shell, _, cx| shell.create_from(id, space, cx),
                window,
                cx,
            );
        }
        if !self.is_looked_at() {
            self.look_now(cx);
        }
        let template = match self.chosen().map(|it| &it.holds) {
            Some(Holds::Template(template)) => Some(template.clone()),
            Some(Holds::Block(_)) => None,
            None => return,
        };
        let Some(look) = &mut self.look else { return };
        let body = match &look.body {
            Some(Ok(body)) => body.clone(),
            None => {
                look.is_wanted = true;
                return cx.notify();
            }
            Some(Err(_)) => return self.look_again(cx),
        };
        let Some(template) = template else {
            return cx.emit(Said::Fill(Fill {
                doc: body,
                labels: Vec::new(),
                is_block: true,
            }));
        };
        if template.variables.is_empty() {
            return self.fill(&template, &body, &HashMap::new(), cx);
        }
        let form = cx.new(|cx| TemplateForm::new(template.variables.clone(), window, cx));
        let answered = cx.subscribe_in(
            &form,
            window,
            move |this, _, event: &Answered, window, cx| {
                match &event.0 {
                    // The answers stay until the text is in the page: someone can keep theirs.
                    Some(answers) => this.fill(&template, &body, answers, cx),
                    None => {
                        this.form = None;
                        this.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
            },
        );
        form.focus_handle(cx).focus(window, cx);
        self.form = Some((form, answered));
        cx.notify();
    }

    fn fill(
        &mut self,
        template: &Template,
        body: &Value,
        answers: &HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(Said::Fill(Fill {
            doc: core::page(body, template, answers, Local::now().date_naive()),
            labels: template.labels.clone(),
            is_block: false,
        }));
    }

    fn in_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        with_shell(&self.shell, act, window, cx);
    }

    fn set_star(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        match on {
            true => self.starred.insert(id.clone()),
            false => self.starred.remove(&id),
        };
        let writing = self
            .copy
            .write(move |store| store.star_template(&id, on), cx);
        cx.spawn(async move |this, cx| {
            let done = writing.await;
            // It shows what the copy has when that didn't work.
            if !matches!(done, Some(Ok(()))) {
                let _ = this.update(cx, |this, cx| this.read(cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// Whether this person may change this one, as far as Jirst knows. Confluence has the last word.
    fn may_change(&self, kind: Only) -> bool {
        match kind {
            Only::Space => self.may_space(),
            Only::Site => self.may_site == Some(true),
            _ => false,
        }
    }

    fn may_space(&self) -> bool {
        self.space.as_ref().is_some_and(|it| {
            let all = it.operations.as_ref();
            let may = |all: &Vec<String>| all.iter().any(|it| it == "manage_templates");
            !it.archived && all.is_none_or(may)
        })
    }

    fn delete(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Holds::Template(it)) = self.shown.get(at).map(|at| &self.all[*at].holds) else {
            return;
        };
        let (template, this) = (it.clone(), cx.weak_entity());
        let title = format!(
            "Delete the template {}? Nobody can bring it back. Pages that were made from it stay.",
            it.name
        );
        self.focus.focus(window, cx);
        let act = move |_: &mut Window, cx: &mut App| {
            let template = template.clone();
            let _ = this.update(cx, |this, cx| this.delete_now(*template, cx));
        };
        confirm(title, ("Delete for good", "Keep it"), act, window, cx);
    }

    fn delete_now(&mut self, template: Template, cx: &mut Context<Self>) {
        let (mut away, shell) = (self.copy.away(), self.shell.clone());
        cx.spawn(async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_templates());
            let name = template.name.clone();
            let deleting = cx.background_spawn(async move {
                match ask.ok().flatten() {
                    Some(ask) => ask.delete(&template, &mut away),
                    None => Err(Asked::Offline.into()),
                }
            });
            let said = match deleting.await {
                Ok(()) => format!("Deleted the template {name}"),
                Err(why) => format!("The template {name} isn't deleted. {}", why_not(&why)),
            };
            let _ = shell.update(cx, |shell, cx| shell.say(said, cx));
            let _ = this.update(cx, |this, cx| this.read(cx));
        })
        .detach();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = row_after(self.cursor, self.shown.len(), event) {
            self.choose(to, cx);
            self.focus.focus(window, cx);
        } else if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
            // Not when a button in the row has it.
            if !self.focus.is_focused(window) {
                return;
            }
            self.use_now(window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    // How it looks.

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = self.all.get(*self.shown.get(at)?)?;
        let has_cursor = at == self.cursor;
        let roles = cx.roles();
        let about = match it.about.is_empty() {
            true => it.kind.name().into(),
            false => it.about.clone(),
        };
        let is_block = it.kind == Only::Blocks;
        let has_star = self.starred.contains(&it.id);
        let id = it.id.clone();
        let star = star(
            format!("star-template-{at}").into(),
            "template",
            &it.name,
            has_star,
            cx,
        )
        .tab_stop(has_cursor)
        .on_click(cx.listener(move |this, _, _, cx| this.set_star(id.clone(), !has_star, cx)));
        let may = self.place == Place::Screen && self.may_change(it.kind);
        let id = it.id.clone();
        let acts = may.then(|| {
            let edit = Button::new(("edit-template", at))
                .ghost()
                .small()
                .icon(IconName::Pencil)
                .tab_stop(has_cursor)
                .accessibility_label(format!("Edit {}", it.name))
                .tooltip("Edit")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let id = id.clone();
                    let act = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                        shell.edit_template(id, cx);
                    };
                    this.in_shell(act, window, cx);
                }));
            let delete = Button::new(("delete-template", at))
                .ghost()
                .small()
                .icon(IconName::Trash)
                .tab_stop(has_cursor)
                .accessibility_label(format!("Delete {}", it.name))
                .tooltip("Delete")
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The row would take the keyboard from the question.
                    cx.stop_propagation();
                    this.delete(at, window, cx);
                }));
            h_flex().flex_shrink_0().child(edit).child(delete)
        });
        let line = h_flex()
            .relative()
            .size_full()
            .px_2()
            .gap_1()
            .rounded(cx.theme().radius)
            .text_sm()
            .map(|line| match has_cursor {
                true => line.bg(roles.selected).child(enter_bar(cx).left(px(2.))),
                false => line.hover(|line| line.bg(roles.hover)),
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(name("template-name", it.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(about.clone()),
                    ),
            )
            .children(acts)
            .when(!is_block, |line| line.child(star));
        let label = format!("{}, {about}", it.name);
        let row = div()
            .id(("template-row", at))
            .role(Role::ListItem)
            .aria_label(label)
            .aria_position_in_set(at)
            .aria_selected(has_cursor)
            .test_support()
            .when(has_cursor, |row| {
                row.track_focus(&self.focus).tab_stop(true)
            })
            .cursor_pointer()
            .w_full()
            .h(ROW)
            .py_0p5()
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.choose(at, cx);
                    this.focus.focus(window, cx);
                    if event.click_count() == 2 {
                        this.use_now(window, cx);
                    }
                }),
            )
            .child(line);
        Some(row.into_any_element())
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.shown.is_empty() {
            return self.nothing(cx);
        }
        let sizes = Rc::new(vec![size(px(0.), ROW); self.shown.len()]);
        let rows = v_virtual_list(
            cx.entity(),
            "template-rows",
            sizes,
            |this, range: Range<usize>, _, cx| {
                stay_in_view(&mut this.cursor, &range, this.shown.len());
                range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
            },
        );
        let rows = rows.size_full().px_2().track_scroll(&self.scroll);
        div()
            .id("template-list")
            .role(Role::List)
            .aria_label("Templates")
            .aria_size_of_set(self.shown.len())
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_key))
            .test_support()
            .size_full()
            .child(rows)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_search = !self.search.read(cx).value().trim().is_empty();
        let text = match () {
            _ if self.asking.is_some() && self.is_partial => "Getting the templates…",
            _ if self.is_partial => "Jirst doesn't have all templates yet.",
            _ if has_search => "No template has these words.",
            _ if self.only == Only::Starred => "Templates with a star come here.",
            _ if self.only == Only::Space => "This space has no templates of its own.",
            _ => "There are no templates here.",
        };
        div()
            .id("no-templates")
            .role(Role::Status)
            .aria_label(text)
            .test_support()
            .p_4()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(text)
            .into_any_element()
    }

    fn preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = self.chosen()?;
        let look = self.look.as_ref().filter(|look| look.id == it.id);
        let muted = cx.roles().text_muted;
        let body = look.and_then(|it| it.body.as_ref());
        let waits = look.is_some_and(|it| it.is_wanted);
        let shown = match body {
            None => h_flex()
                .id("template-waits")
                .role(Role::Status)
                .gap_2()
                .text_sm()
                .text_color(muted)
                .child(Spinner::new().small())
                .child("Confluence makes the text…")
                .into_any_element(),
            Some(Err(why)) => v_flex()
                .id("template-problem")
                .role(Role::Status)
                .aria_label(why.clone())
                .test_support()
                .gap_2()
                .items_start()
                .text_sm()
                .child(why.clone())
                .child(
                    Button::new("template-again")
                        .small()
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.look_again(cx))),
                )
                .into_any_element(),
            Some(Ok(_)) => {
                let blocks = look.map(|it| it.blocks.clone()).unwrap_or_default();
                let id = SharedString::from(format!("preview {}", it.id));
                RichText::new(id, blocks, Rc::default()).into_any_element()
            }
        };
        let label = match it.kind {
            Only::Blocks => "Insert block",
            _ => "Use template",
        };
        let use_it = Button::new("use-template")
            .primary()
            .small()
            .label(label)
            .loading(waits)
            .accessibility_label(format!("{label}: {}", it.name))
            .on_click(cx.listener(|this, _, window, cx| this.use_now(window, cx)));
        let view = v_flex()
            .id("template-preview")
            .role(Role::Group)
            .aria_label(format!("Preview of {}", it.name))
            .test_support()
            .size_full()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_sm()
                            .child(name("preview-name", it.name.clone())),
                    )
                    .child(use_it),
            )
            .child(
                div()
                    .id("template-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_3()
                    .child(shown),
            );
        Some(view.into_any_element())
    }

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let (now, has_space) = (self.only, self.space.is_some());
        let is_beside = self.place == Place::Beside;
        let only = Button::new("template-kind")
            .small()
            .label(now.name())
            .dropdown_caret(true)
            .accessibility_label(format!("Show: {}", now.name()))
            .dropdown_menu(move |menu, _, _| {
                let all = Only::ALL.into_iter();
                let all = all.filter(|it| has_space || *it != Only::Space);
                let all = all.filter(|it| is_beside || *it != Only::Blocks);
                all.fold(menu, |menu, only| {
                    let weak = weak.clone();
                    let item = PopupMenuItem::new(only.name()).checked(only == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            (this.only, this.cursor) = (only, 0);
                            this.sift(cx);
                        });
                    }))
                })
            });
        let search = Input::new(&self.search)
            .id("template-search")
            .small()
            .aria_label("Search templates");
        // Down goes on in the list.
        let search = div()
            .flex_1()
            .min_w(px(120.))
            .child(search)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "down" && !this.shown.is_empty() {
                    this.focus.focus(window, cx);
                    cx.stop_propagation();
                }
            }));
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_3()
            .py_2()
            .gap_2()
            .child(search)
            .child(only)
            .into_any_element()
    }

    /// The buttons to make a new one, on the screen.
    fn makers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let button = |id: &'static str, label: &'static str, space: Option<u64>| {
            Button::new(id)
                .small()
                .icon(IconName::Plus)
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                        shell.new_template(space, cx);
                    };
                    this.in_shell(act, window, cx);
                }))
                .into_any_element()
        };
        let own = self
            .may_space()
            .then(|| button("new-space-template", "New template", self.space_id()));
        let site = (self.may_site == Some(true))
            .then(|| button("new-site-template", "New for the whole site", None));
        own.into_iter().chain(site).collect()
    }

    /// What this person began and didn't save.
    fn begun(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines = self.drafts.iter().map(|(id, title)| {
            let draft = *id;
            let text = SharedString::from(format!("{title} has changes that aren't saved"));
            h_flex()
                .id(("template-draft", draft as u64))
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .px_3()
                .py_1()
                .gap_2()
                .rounded(cx.theme().radius)
                .bg(cx.roles().warning_tint)
                .text_sm()
                .child(div().flex_1().min_w_0().child(text))
                .child(
                    Button::new(("go-on-template", draft as u64))
                        .small()
                        .label("Go on")
                        .accessibility_label(format!("Go on with {title}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let act =
                                move |shell: &mut Shell,
                                      window: &mut Window,
                                      cx: &mut Context<Shell>| {
                                    shell.write_template(draft, window, cx);
                                };
                            this.in_shell(act, window, cx);
                        })),
                )
                .into_any_element()
        });
        lines.collect()
    }
}

pub fn name_of(draft: &TemplateDraft) -> SharedString {
    match draft.says.name.trim() {
        "" => "A new template".into(),
        name => name.to_string().into(),
    }
}

fn one(template: Template) -> One {
    let kind = match template.from {
        From::Space(_) => Only::Space,
        From::Site => Only::Site,
        From::Blueprint => Only::Confluence,
    };
    One {
        id: template.id.clone(),
        name: template.name.clone().into(),
        about: template.about.clone().into(),
        kind,
        words: fold(&format!("{} {}", template.name, template.about)),
        holds: Holds::Template(Box::new(template)),
    }
}

impl Render for Templates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = cx.roles().line;
        let note = self.trouble.clone().map(|why| Note {
            text: match self.all.is_empty() {
                true => "Jirst couldn't get the templates.".into(),
                false => "This can be out of date.".into(),
            },
            detail: why,
            is_problem: true,
            button: Some(
                Button::new("ask-templates-again")
                    .small()
                    .label("Try again")
                    .on_click(cx.listener(|this, _, window, cx| {
                        // The button goes away.
                        this.focus_handle(cx).focus(window, cx);
                        this.ask(cx);
                    })),
            ),
        });
        let notes = notes_below(note.into_iter().collect(), cx);
        let root = v_flex()
            .id("templates")
            .role(Role::Group)
            .aria_label("Templates")
            .test_support()
            .track_focus(&self.whole)
            .size_full();
        if self.place == Place::Beside {
            let title = h_flex()
                .flex_shrink_0()
                .pl_3()
                .pr_1()
                .pt_1()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Start from a template"),
                )
                .child(
                    Button::new("close-templates")
                        .ghost()
                        .small()
                        .icon(IconName::X)
                        .accessibility_label("Close the templates")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Said::Close))),
                );
            let root = root.child(title);
            if let Some((form, _)) = &self.form {
                return root.child(div().flex_1().min_h_0().child(form.clone()));
            }
            return root
                .child(self.head(cx))
                .child(div().flex_1().min_h_0().child(self.list(cx)))
                .children(self.preview(cx).map(|it| {
                    div()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(line)
                        .child(it)
                }))
                .children(notes);
        }
        let of: SharedString = match &self.space {
            Some(space) => format!("Templates of {}", space.name).into(),
            None => "Templates".into(),
        };
        let title = top_row(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("templates-of", of)),
            )
            .children(self.makers(cx));
        let begun = self.begun(cx);
        root.child(title)
            .children((!begun.is_empty()).then(|| {
                v_flex()
                    .id("begun-templates")
                    .flex_shrink_0()
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .px_3()
                    .pt_2()
                    .gap_1()
                    .children(begun)
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(240.))
                            .max_w(px(480.))
                            .child(self.head(cx))
                            .child(div().flex_1().min_h_0().child(self.list(cx))),
                    )
                    .children(self.preview(cx).map(|it| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .border_l_1()
                            .border_color(line)
                            .child(it)
                    })),
            )
            .children(notes)
    }
}

pub fn screen(space: Option<u64>) -> Screen {
    Screen::Wiki(WikiScreen::Templates {
        space: space.map(|it| it.to_string()),
    })
}

pub fn edit_screen(draft: i64) -> Screen {
    Screen::Wiki(WikiScreen::TemplateDraft {
        draft: draft.to_string(),
    })
}

impl Shell {
    /// `None` without sync. Then nobody can be asked.
    pub(super) fn ask_templates(&self) -> Option<Arc<dyn AskTemplates>> {
        self.wiki.templates.ask.clone().or_else(|| {
            let ask = self.sync.as_ref().and_then(|it| it.wiki())?.ask();
            Some(Arc::new(ask) as Arc<dyn AskTemplates>)
        })
    }

    /// A list on the screen shows what is there now.
    pub(super) fn templates_changed(&mut self, cx: &mut Context<Self>) {
        for list in self.screens.all::<Templates>() {
            list.update(cx, |it, cx| it.read(cx));
        }
    }

    /// A new page in this space, or where someone is, that starts from this template.
    pub(super) fn create_from(
        &mut self,
        template: String,
        space: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let space = space.or_else(|| self.below_here(cx).map(|it| it.space.id));
        let Some(space) = space else {
            return self.say("Open a space first, so the page has a place".into(), cx);
        };
        let spot = Spot {
            make: MakeAs::Page,
            space,
            parent: None,
        };
        self.start_draft(spot, String::new(), Some(template), cx);
    }

    /// Starts writing a template for a space, or for the site without one.
    pub(super) fn new_template(&mut self, space: Option<u64>, cx: &mut Context<Self>) {
        let draft = TemplateDraft::new(space, None);
        let writing = self
            .wiki
            .copy
            .write(move |store| store.add_template_draft(&draft), cx);
        self.open_template_draft(
            async move {
                match writing.await {
                    Some(Ok(id)) => Ok(id),
                    _ => Err(super::edit::NOT_NOW.into()),
                }
            },
            cx,
        );
    }

    /// Opens a template for changing it, as the site has it now.
    pub(super) fn edit_template(&mut self, id: String, cx: &mut Context<Self>) {
        let (ask, mut away) = (self.ask_templates(), self.wiki.copy.away());
        let asked = cx.background_spawn(async move {
            match ask {
                Some(ask) => ask.edit(&id, &mut away),
                None => Err(Asked::Offline.into()),
            }
        });
        self.say("Opening the template…".into(), cx);
        self.open_template_draft(
            async move {
                let failed = |why| format!("This template can't be opened. {}", why_not(&why));
                asked.await.map_err(failed)
            },
            cx,
        );
    }

    /// Whoever asks for it goes on typing there, also after a click that left the keyboard nowhere.
    fn write_template(&mut self, draft: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.go(edit_screen(draft), window, cx);
        if let Some(focus) = self.wiki_focus(cx) {
            focus.focus(window, cx);
        }
    }

    fn open_template_draft(
        &mut self,
        draft: impl Future<Output = Result<i64, String>> + 'static,
        cx: &mut Context<Self>,
    ) {
        let (window, from) = (self.window, self.screens.wiki().cloned());
        cx.spawn(async move |this, cx| {
            let done = draft.await;
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |shell, cx| match done {
                    // Someone who went elsewhere stays there. The list has it.
                    Ok(_) if shell.screens.wiki() != from.as_ref() => shell.templates_changed(cx),
                    Ok(draft) => shell.write_template(draft, window, cx),
                    Err(why) => shell.say(why, cx),
                })
            });
        })
        .detach();
    }
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    if !shell.has_tree_here() {
        return Vec::new();
    }
    let mut all = vec![Command {
        name: "Templates".into(),
        icon: IconName::LayoutGrid,
        keys: None,
        run: |shell, window, cx| {
            let space = shell.below_here(cx).map(|it| it.space.id);
            shell.go(screen(space), window, cx);
        },
    }];
    let page = shell.open_page();
    if page.is_some_and(|it| it.read(cx).editor.is_some()) {
        all.push(Command {
            name: "Start this page from a template".into(),
            icon: IconName::LayoutGrid,
            keys: None,
            run: |shell, window, cx| {
                shell.in_editor(super::edit::EditPage::open_templates, window, cx);
            },
        });
    }
    all
}
