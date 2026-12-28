//! Content of Confluence on the screen: a page, live doc or blog post with its text, and what
//! Jirst can say about a folder, whiteboard, database, smart link or slides.
//!
//! It shows what the local copy has, at once. What a feature adds goes in one of the lists below.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Context, DragMoveEvent, Entity, ExternalPaths, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, ListOffset, Pixels, Render, Role, SharedString, Subscription, Task,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{ElementExt, h_flex, live_region::LiveRegion, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    edits::is_new,
    permalink::{self, SiteLink},
    site::SiteUrl,
    store::{DbKey, StoreError},
    wiki::{
        Asked, Content, FileOf, Kind, LayerKind, Space, Store, Text, Version, WikiEvent,
        calls::{comments::who_likes, content::link_address},
        edits::{
            DELETE_VERSION, DraftPlace, RESTORE_VERSION, Remark, WikiEdit, WikiState, tick_in_text,
        },
        links::{link_to, make_whole},
        reading_time,
    },
};
use serde_json::Value;
use url::Url;

use super::{
    actions::{self, Target},
    comments::{self, Talks},
    copy::WikiCopy,
    database::DatabaseView,
    details::{self, Details},
    edit::{self, EditPage, Shows},
    edit_bar,
    halves::Halves,
    header, inline,
    links::{Link, look_of, with_shell},
    macros::PageMacros,
    media::PageMedia,
    outline,
    page_files::{DROP, NOT_ALLOWED, may_add},
    related,
    screens::WikiScreen,
    side_panel,
    tasks::NO_ID,
    title_look,
    versions::{self, Asks, History},
};
use crate::{
    editor::RichTextEvent,
    new_files,
    palette::Command,
    panel::{
        rich_text::{Around, Open, Picture, Reader, RichText, TickFn, Title},
        title_of_item,
    },
    screens::Screen,
    shell::{LocalCopy, Shell},
    theme::{ActiveRoles, lifted_shadow},
};

/// A part of a page. It draws nothing when there is nothing to say.
pub type Slot = fn(&PageView, &mut Window, &mut Context<PageView>) -> Option<AnyElement>;

/// Above the text, and scrolls with it.
const HEADER: &[Slot] = &[
    title_look::cover,
    actions::refusals,
    header::life,
    edit_bar::draft,
    edit_bar::remarks,
    header::title,
    header::byline,
    header::nothing_yet,
];
/// At the end of the row above the page, which stays.
const ACTIONS: &[Slot] = &[
    header::trouble,
    edit_bar::waiting,
    versions::waiting,
    outline::button,
    inline::button,
    details::button,
    versions::button,
    actions::lock,
    actions::star,
    header::copy_link,
    header::in_browser,
    edit_bar::edit,
    actions::more,
    side_panel::buttons,
];
/// Below the text.
const BELOW: &[Slot] = &[
    header::opens,
    header::children,
    header::labels,
    comments::like,
    related::list,
    comments::below,
];
/// Right of the text, when there is room for both.
const SIDE: &[Slot] = &[
    details_column,
    inline::column,
    inline::card,
    outline::column,
];

/// With this much, the text keeps its whole width next to what is at the side.
const ROOM_FOR_SIDE: Pixels = px(1010.);
/// From then on, someone looked at it.
const VISITED: Duration = Duration::from_millis(500);
/// How long a comment that a link goes to may take to come.
const COMMENT_COMES: Duration = Duration::from_secs(10);
/// More parents than this is a loop.
const MOST_ABOVE: usize = 100;

fn details_column(
    page: &PageView,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let has_room = page.has_room_for_details();
    has_room.then(|| details::panel(page, false, window, cx))?
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Main,
    Side,
}

/// Where in a page someone starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    /// What stands behind the `#`.
    Heading(String),
    Comment(u64),
    /// Where the text mentions this account first.
    Mention(String),
    /// The first action item that this account still has to do.
    Task(String),
    /// By its id, such as `att123`. It opens over the page, as when someone presses it there.
    File(String),
    /// An older version, by its number.
    Version(u64),
    /// Of a database, by its id.
    Entry(String),
}

/// Everything around the text, read at once.
pub struct About {
    pub content: Content,
    /// For a draft that is only here.
    first: Option<DraftPlace>,
    /// What the actions of a page look at.
    pub target: Target,
    pub space: Option<Space>,
    /// The parents, the highest first, without the overview of the space.
    pub above: Vec<(u64, SharedString)>,
    /// Above those is something that this person can't see.
    pub has_hidden_parent: bool,
    /// What is directly below something that has no text.
    pub below: Vec<Content>,
    /// The addresses of the parents and of what is below.
    pub links: HashMap<u64, Url>,
    /// The copy has the whole tree, so nothing below means nothing.
    pub is_copied: bool,
    pub changed_by: Option<SharedString>,
    pub owner: Option<SharedString>,
    pub made_by: Option<SharedString>,
    /// The classification that waits to go: the id of a level, or `None` for that of the space.
    pub new_level: Option<Option<String>>,
    /// The names of the files, by what the text calls them.
    files: HashMap<String, SharedString>,
}

impl About {
    fn read(store: &Store, site: &SiteUrl, id: u64) -> Result<Option<About>, StoreError> {
        let Some(content) = store.content(id)? else {
            return Ok(None);
        };
        let space = store.space(content.space)?;
        let home = space.as_ref().and_then(|it| it.home);
        let first = store.draft_place(id)?;
        let mut above: Vec<(u64, SharedString)> = Vec::new();
        let mut has_hidden_parent = false;
        // A folder has another address than a page.
        let mut links = HashMap::new();
        let mut link = |it: &Content| {
            let url = space
                .as_ref()
                .and_then(|space| link_to(site, &space.key, it, None, None));
            links.extend(url.map(|url| (it.id, url)));
        };
        if let Some(home) = home.map(|it| store.content(it)).transpose()?.flatten() {
            link(&home);
        }
        let mut next = match first {
            // A blog post isn't in the tree.
            Some(_) if content.kind == Kind::Blog => None,
            Some(first) => first.spot.parent,
            None => content.parent,
        };
        // The overview counts too, although it isn't in `above`.
        let mut seen = HashSet::from([id]);
        while let Some(parent) = next.take() {
            if !seen.insert(parent) || seen.len() > MOST_ABOVE {
                break;
            }
            match store.content(parent)? {
                Some(it) => {
                    link(&it);
                    next = it.parent;
                    // The space stands for it.
                    if Some(parent) != home {
                        above.push((parent, it.title.into()));
                    }
                }
                // While the first copy goes on, it can still come.
                None => has_hidden_parent = store.is_copied()?,
            }
        }
        above.reverse();
        let below = match has_text(content.kind) {
            true => Vec::new(),
            false => store.children(id)?,
        };
        below.iter().for_each(&mut link);
        let name = |id: &Option<String>| -> Result<Option<SharedString>, StoreError> {
            let name = id.as_deref().map(|id| store.person(id)).transpose()?;
            Ok(name.flatten().map(SharedString::from))
        };
        let files = store.files(id)?.into_iter();
        let files = files.map(|it| (it.media, it.name.into()));
        let Some(target) = Target::read(store, id)? else {
            return Ok(None);
        };
        Ok(Some(About {
            first,
            new_level: store.classification(id)?,
            target,
            space,
            above,
            has_hidden_parent,
            below,
            links,
            is_copied: store.is_copied()?,
            changed_by: name(&content.changed_by)?,
            owner: name(&content.owner)?,
            made_by: name(&content.made_by)?,
            files: files.collect(),
            content,
        }))
    }

    /// Whether something about these shows here.
    fn has_any(&self, ids: &[u64]) -> bool {
        let above = self.above.iter().map(|it| it.0);
        let mut all = above.chain(self.below.iter().map(|it| it.id));
        // Something that comes back can be a parent that was missing.
        all.any(|id| ids.contains(&id)) || self.has_hidden_parent
    }
}

pub fn has_text(kind: Kind) -> bool {
    matches!(kind, Kind::Page | Kind::Blog)
}

/// Why there may be something newer than what shows.
#[derive(Clone, PartialEq)]
pub enum Trouble {
    Asked(Asked),
    /// The local copy couldn't be read.
    Unread,
}

/// What a link shows instead of its address, and whether it goes to a page that doesn't exist.
type Titles = Rc<RefCell<HashMap<String, (Option<Title>, bool)>>>;
type AskAddress = Arc<dyn Fn(u64) -> Option<Option<String>> + Send + Sync>;

pub struct PageView {
    pub id: u64,
    pub place: Where,
    pub(super) shell: WeakEntity<Shell>,
    pub(super) copy: WikiCopy,
    /// To read the copy of Jira on another thread.
    pub(super) jira_at: (PathBuf, DbKey),
    /// That of Jira, which has the settings. The main window can be busy when a page needs one.
    pub(super) jira: LocalCopy,
    pub(super) site: SiteUrl,
    /// The account of this person.
    pub me: String,
    /// Files that someone drags are over it.
    files_over: bool,
    /// `None` until the copy has it, and after it is gone.
    pub about: Option<About>,
    pub is_gone: bool,
    pub trouble: Option<Trouble>,
    /// When Confluence last said that this is all.
    pub checked: Option<DateTime<Utc>>,
    /// The text on the screen: that of the copy, or what this person published since.
    pub(super) text: Option<Text>,
    /// This person did something, so what comes in now is no news.
    pub(super) is_own: bool,
    /// The open editor, in the place of the text.
    pub editor: Option<Entity<EditPage>>,
    /// The versions, in the place of the text.
    pub history: Option<Entity<History>>,
    pub(super) version_asks: Rc<RefCell<Option<Asks>>>,
    /// The versions that Confluence still has to restore or delete.
    pub version_edits: Vec<WikiEdit>,
    /// What is in it, for a database. It is in the place of the text.
    pub database: Option<Entity<DatabaseView>>,
    /// Someone chose "Edit" elsewhere, and the text may not be here yet.
    pub edits_soon: bool,
    /// The same for "Publish".
    pub publishes_soon: bool,
    /// The same for what a publish needs, see [`PageView::ask_about_publish`].
    pub asks_soon: bool,
    /// It came on the screen, so a live doc opens for editing.
    opens_live: bool,
    /// The live docs that someone chose to only read, until Jirst closes.
    pub(super) only_read: Rc<RefCell<HashSet<u64>>>,
    /// Where it goes when it is published, for a page that is only here.
    pub first: Option<DraftPlace>,
    /// A file to open when it is on the screen again, because that takes a window.
    opens_soon: Option<adf::Media>,
    /// When this person changed it last without publishing that.
    pub draft: Option<DateTime<Utc>>,
    /// What isn't in Confluence yet of what they published.
    pub publish: Option<WikiEdit>,
    pub remarks: Vec<Remark>,
    /// What Confluence didn't take of what is around it, such as a label.
    pub refused: Vec<WikiEdit>,
    /// A header picture that isn't in Confluence yet, by its temporary id.
    pub new_cover: Option<(String, Picture)>,
    /// Someone changed it while this person was reading.
    newer: Option<Text>,
    /// Boxes in the text that were pressed and aren't in the copy yet: the number of the press, the
    /// id in the text, and whether it is done.
    ticking: Vec<(u64, String, bool)>,
    presses: u64,
    pub reader: Entity<Reader>,
    pub(super) around: Rc<Around>,
    /// For parts of an old text: macros are only a box there.
    pub(super) around_still: Rc<Around>,
    pub(super) macros: Rc<PageMacros>,
    titles: Titles,
    files: Rc<RefCell<HashMap<String, SharedString>>>,
    pub(super) media: Entity<PageMedia>,
    /// Still on the way there.
    goal: Option<Goal>,
    /// The heading that someone is at, by its place in [`Reader::headings`].
    pub heading: Option<usize>,
    /// Around everything, to know where the keyboard is.
    pub(super) root: FocusHandle,
    pub outline: outline::Outline,
    /// How many words the text on the screen has.
    pub words: usize,
    /// The views that were known when it came on the screen. News waits, or the byline would grow
    /// while someone reads.
    pub views: Option<u64>,
    /// `None` when they aren't open.
    pub details: Option<Details>,
    pub details_button: FocusHandle,
    pub(super) common_details: details::Common,
    pub(super) talks: Talks,
    pub(super) halves: Entity<Halves>,
    /// What the text on the screen has besides its own marks of comments.
    pub(super) shown_marks: Vec<(String, std::ops::Range<usize>)>,
    pub related: related::Shown,
    /// The keyboard goes through what is below a folder with these.
    pub rows: Vec<(u64, FocusHandle)>,
    /// The one that Tab goes to.
    pub row: usize,
    /// It left while the keyboard can be on it.
    pub(super) lost: Vec<FocusHandle>,
    pub(super) width: Rc<Cell<Pixels>>,
    /// Where a smart link goes, once Confluence said so. The inner one is `None` without an address.
    pub address: Option<Option<SharedString>>,
    /// Asks Confluence for the address of a smart link, on another thread. `None` when that fails.
    pub(super) questions: Option<AskAddress>,
    /// Asks for that address. `None` when it may be asked again.
    _asking: Option<Task<()>>,
    _visit: Option<Task<()>>,
    _waiting: Option<Task<()>>,
    _following: [Subscription; 3],
}

impl PageView {
    pub fn new(id: u64, place: Where, shell: &Shell, cx: &mut Context<Shell>) -> Entity<PageView> {
        let (weak, copy) = (cx.weak_entity(), shell.wiki.copy.clone());
        let jira = shell.copy.clone();
        let session = shell.session();
        let jira_at = (session.db_path.clone(), session.db_key.clone());
        let site = shell.session().credentials.site.clone();
        let places = shell.wiki.places.clone();
        let only_read = shell.wiki.only_read.clone();
        // Whoever comes by a link goes to the top after this.
        let was = places.borrow().get(&id).copied();
        let is_signed_out = shell.wiki.is_signed_out;
        let sync = shell.sync.as_ref().and_then(|it| it.wiki());
        let ask = sync.map(|it| it.ask());
        let media = {
            let (session, reader) = (shell.session(), shell.copy.reader());
            let media = PageMedia::new(id, &copy, session, reader, weak.clone(), ask.clone());
            cx.new(|cx: &mut Context<PageMedia>| {
                let gone = |media: &mut PageMedia, cx: &mut App| media.take_back_all(cx);
                cx.on_release(gone).detach();
                media
            })
        };
        if let Some(questions) = &ask {
            shell.wiki.macros.asks(questions.clone());
        }
        let common_details = shell.wiki.details.clone();
        if let Some(questions) = &ask {
            common_details.asks(questions);
        }
        let halves = shell.wiki.halves.clone();
        let version_asks = shell.wiki.versions.clone();
        if let Some(questions) = &ask {
            let mut asks = version_asks.borrow_mut();
            asks.get_or_insert_with(|| Asks::new(questions));
        }
        let me = shell.session().account.account_id.clone();
        let my_name = shell.session().account.display_name.clone().into();
        let likers = ask.clone().map(|questions| {
            let ask = move |id| questions.ask(|it| who_likes(it, id));
            Arc::new(ask) as comments::AskLikers
        });
        let questions = ask.map(|questions| {
            let ask = move |id| questions.ask(|it| link_address(it, id)).ok();
            Arc::new(ask) as AskAddress
        });
        cx.new(|cx| {
            let reader = cx.new(|cx| Reader::new(Rc::new([]), cx));
            let (titles, files) = (Rc::default(), Rc::default());
            let macros = PageMacros::new(id, shell, &weak, cx);
            let macros = Rc::new(macros);
            let talks = Talks::new(my_name, likers, cx);
            let around = |cx: &Context<PageView>| {
                let jira = jira.clone();
                around(
                    &weak, place, &site, &copy, jira, &titles, &files, &media, cx,
                )
            };
            let synced = |macros: &Rc<PageMacros>| {
                let macros = macros.clone();
                Box::new(move |id: &str, cx: &mut App| macros.synced(id, cx))
            };
            let mut around_still = around(cx);
            around_still.synced = synced(&macros);
            let around_still = Rc::new(around_still);
            let mut around = around(cx);
            around.synced = synced(&macros);
            around.macros = Some(macros.clone());
            let marks = talks.marks.clone();
            around.comments =
                Box::new(move |id| marks.borrow().get(id).copied().unwrap_or_default());
            let this = cx.weak_entity();
            reader.read(cx).list().set_scroll_handler(move |_, _, cx| {
                // The list is still busy with it.
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| this.follow_heading(cx));
                });
            });
            let following = cx.observe(&reader, |this: &mut PageView, _, cx| {
                this.follow_heading(cx);
                cx.notify();
            });
            let loading = cx.observe(&media, |_, _, cx| cx.notify());
            let writing = cx.observe(&halves, |_, _, cx| cx.notify());
            cx.on_release(move |page: &mut PageView, cx| {
                page.macros.close();
                let place = page.place(cx);
                if page.place == Where::Main {
                    places.borrow_mut().insert(page.id, place);
                }
            })
            .detach();
            let mut page = PageView {
                id,
                place,
                shell: weak,
                copy,
                jira_at,
                jira,
                site,
                me,
                about: None,
                is_gone: false,
                trouble: is_signed_out.then_some(Trouble::Asked(Asked::SignIn)),
                checked: None,
                text: None,
                is_own: false,
                editor: None,
                history: None,
                version_asks,
                version_edits: Vec::new(),
                database: None,
                edits_soon: false,
                publishes_soon: false,
                asks_soon: false,
                opens_live: false,
                only_read,
                first: None,
                opens_soon: None,
                files_over: false,
                draft: None,
                publish: None,
                remarks: Vec::new(),
                refused: Vec::new(),
                new_cover: None,
                newer: None,
                ticking: Vec::new(),
                presses: 0,
                reader,
                around: Rc::new(around),
                around_still,
                macros,
                titles,
                files,
                media,
                goal: None,
                heading: None,
                root: cx.focus_handle(),
                outline: outline::Outline::new(cx),
                words: 0,
                views: None,
                details: None,
                details_button: cx.focus_handle(),
                common_details,
                talks,
                halves,
                shown_marks: Vec::new(),
                related: related::Shown::default(),
                rows: Vec::new(),
                row: 0,
                lost: Vec::new(),
                width: Rc::default(),
                address: None,
                questions,
                _asking: None,
                _visit: None,
                _waiting: None,
                _following: [following, loading, writing],
            };
            page.show(cx);
            if let (Where::Main, Some(place)) = (place, was) {
                page.go_to_place(place, cx);
            }
            page
        })
    }

    /// It comes on the screen, for the first time or again.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        (self.edits_soon, self.publishes_soon, self.asks_soon) = (false, false, false);
        self.opens_live = true;
        // It heard nothing while it wasn't on the screen.
        self.media.update(cx, |media, _| media.forget_lists(None));
        self.macros.shown(cx);
        self.views = self.common_details.views(self.id);
        self.talks_since();
        self.read(cx);
        if let Some(database) = &self.database {
            database.update(cx, |it, cx| it.load(cx));
        }
        // Someone goes on with what they started.
        self.edits_soon = self.first.is_some() && self.editor.is_none();
        self.refresh_details(cx);
        self._visit = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VISITED).await;
            let _ = this.update(cx, |this, cx| {
                let me = Some(cx.entity());
                let shell = this.shell();
                // Someone can have gone on by then.
                if shell.is_some_and(|it| it.read(cx).shown_pages().contains(&me)) {
                    let visiting = this.copy.visited(this.id, cx);
                    let shell = this.shell.clone();
                    cx.spawn(async move |_, cx| {
                        visiting.await;
                        let _ = shell.update(cx, |shell, cx| shell.page_notices_changed(cx));
                    })
                    .detach();
                    this.find_related(cx);
                }
            });
        }));
    }

    /// Where a smart link goes isn't in the copy.
    fn ask_address(&mut self, cx: &mut Context<Self>) {
        let kind = self.about.as_ref().map(|it| it.content.kind);
        if kind != Some(Kind::Link) || self.address.is_some() || self._asking.is_some() {
            return;
        }
        let (id, Some(questions)) = (self.id, self.questions.clone()) else {
            return;
        };
        self._asking = Some(cx.spawn(async move |this, cx| {
            let asking = cx.background_spawn(async move { questions(id) });
            let answer = asking.await;
            let _ = this.update(cx, |this: &mut PageView, cx| {
                // After a failure the next news about it asks again.
                this._asking = None;
                this.address = answer.map(|it| it.map(SharedString::from));
                cx.notify();
            });
        }));
    }

    pub(super) fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.upgrade()
    }

    pub(super) fn with_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        with_shell(&self.shell, act, window, cx);
    }

    /// What it is, such as "Blog post".
    pub fn kind(&self) -> &'static str {
        let content = self.about.as_ref().map(|it| &it.content);
        content.map_or("Page", |it| look_of(it.kind, it.live).1)
    }

    pub fn is_offline(&self, cx: &App) -> bool {
        let shell = self.shell.upgrade();
        shell.is_some_and(|it| it.read(cx).is_offline())
    }

    /// Someone came for the page itself, and not for a comment, an old version or a file.
    pub(super) fn is_plain(&self) -> bool {
        self.goal.is_none() && self.history.is_none()
    }

    /// It is the first page of its space.
    pub fn is_overview(&self) -> bool {
        let space = self.about.as_ref().and_then(|it| it.space.as_ref());
        space.is_some_and(|it| it.home == Some(self.id)) && self.place == Where::Main
    }

    pub(super) fn site(&self) -> &SiteUrl {
        &self.site
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        if let Some(editor) = &self.editor {
            let editor = editor.read(cx);
            return match editor.is_resting {
                true => self.root.clone(),
                false => editor.focus(cx),
            };
        }
        if let Some(history) = &self.history {
            return history.read(cx).focus(cx);
        }
        if let Some(database) = &self.database {
            return database.read(cx).focus(cx);
        }
        self.reader.focus_handle(cx)
    }

    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.root.contains_focused(window, cx)
    }

    /// How far it is scrolled.
    pub fn place(&self, cx: &App) -> ListOffset {
        self.reader.read(cx).list().logical_scroll_top()
    }

    pub fn go_to_place(&mut self, place: ListOffset, cx: &mut Context<Self>) {
        self.reader.update(cx, |reader, cx| {
            reader.list().scroll_to(place);
            cx.notify();
        });
    }

    /// In the browser.
    pub fn url(&self) -> Option<Url> {
        match &self.about {
            Some(_) => self.link(None),
            // One that isn't in the copy can still be there.
            None => self.address_by_id(),
        }
    }

    fn address_by_id(&self) -> Option<Url> {
        self.address_of(self.id)
    }

    pub(super) fn address_of(&self, id: u64) -> Option<Url> {
        let site = &self.site;
        Url::parse(&format!("{site}/wiki/pages/viewpage.action?pageId={id}")).ok()
    }

    pub(super) fn link(&self, anchor: Option<&str>) -> Option<Url> {
        let about = self.about.as_ref()?;
        let space = about.space.as_ref()?;
        link_to(&self.site, &space.key, &about.content, anchor, None)
    }

    pub fn text_width(&self) -> adf::Width {
        let content = self.about.as_ref().map(|it| &it.content);
        match content.is_some_and(title_look::is_wide) {
            true => adf::Width::Full,
            false => adf::Width::Text,
        }
    }

    /// To the heading that someone is at.
    pub fn link_to_heading(&self, cx: &App) -> Option<Url> {
        let headings = self.reader.read(cx).headings();
        self.link(Some(&headings.get(self.heading?)?.name))
    }

    pub fn is_wide(&self) -> bool {
        self.place == Where::Main && self.width.get() >= ROOM_FOR_SIDE
    }

    /// Whether they are beside the text and not over it.
    pub(super) fn has_room_for_details(&self) -> bool {
        self.place == Where::Main && self.width.get() >= details::ROOM
    }

    /// How long reading it takes. `None` without words.
    pub fn minutes(&self) -> Option<usize> {
        reading_time::minutes(self.words)
    }

    /// What a link shows here instead of its address.
    pub(super) fn title_of(&self, url: &str) -> Option<Title> {
        (self.around.title)(url)
    }

    /// Whether the row at the top has more buttons than room.
    pub fn is_tight(&self) -> bool {
        self.place == Where::Side && self.width.get() < px(480.)
    }

    /// Nobody asked Confluence for it yet, and there is nothing to read.
    pub fn waits_for_sync(&self) -> bool {
        let content = self.about.as_ref().map(|it| it.content.kind);
        let is_empty = content.is_none_or(|kind| has_text(kind) && self.text.is_none());
        is_empty && !self.is_gone && self.trouble.is_none() && self.checked.is_none()
    }

    pub fn has_newer(&self) -> bool {
        self.newer.is_some()
    }

    pub fn is_narrow(&self) -> bool {
        self.width.get() < px(640.)
    }

    /// Reads everything from the local copy again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.read_some(true, cx);
    }

    fn read_some(&mut self, with_text: bool, cx: &mut Context<Self>) {
        let (id, site, asks) = (self.id, self.site.clone(), self.asks_talks(cx));
        let read = self.copy.read(|store| {
            let about = About::read(store, &site, id)?;
            let text = match &about {
                Some(it) if with_text && has_text(it.content.kind) => match store.shown(id)? {
                    // Nobody published it yet, so what it has is a draft.
                    None if is_new(it.content.id) => store.layers(id)?.pop().map(|it| it.text),
                    text => text,
                },
                _ => None,
            };
            let edits = store.edits()?;
            let space = about.as_ref().map_or(0, |it| it.content.space);
            let refused = actions::refused(&edits, id, space);
            let edits = edits.into_iter().filter(|it| it.content == id);
            let steps = [RESTORE_VERSION, DELETE_VERSION];
            let (versions, edits): (Vec<_>, Vec<_>) =
                edits.partition(|it| steps.contains(&&*it.step));
            let publish = publish_of(edits);
            let remarks = store.remarks(id)?;
            let own = (store.draft_of(id)?, publish, remarks, versions, refused);
            let talks = match &about {
                Some(it) if has_text(it.content.kind) => {
                    Some(comments::Known::read(store, id, &asks)?)
                }
                _ => None,
            };
            Ok((about, text, own, talks))
        });
        cx.notify();
        let Ok(read) = read else {
            // What is here stays.
            self.trouble = Some(Trouble::Unread);
            return;
        };
        self.titles.borrow_mut().clear();
        let mut level_went = false;
        match read {
            // It waits for someone to agree with a new copy.
            None if self.copy.is_shut() => self.trouble = Some(Trouble::Unread),
            None => {}
            Some((about, text, own, talks)) => {
                let was_restoring = self.is_restoring();
                (
                    self.draft,
                    self.publish,
                    self.remarks,
                    self.version_edits,
                    self.refused,
                ) = own;
                // What was restored can come together with the news that it is done.
                let mut left = self.version_edits.iter();
                let is_restored = was_restoring && left.all(|it| it.step != RESTORE_VERSION);
                self.is_own |= is_restored;
                if self.trouble == Some(Trouble::Unread) {
                    self.trouble = None;
                }
                match about {
                    Some(about) => {
                        self.is_gone = false;
                        self.first = about.first;
                        let had = self.about.as_ref().is_some_and(|it| it.new_level.is_some());
                        level_went = had && about.new_level.is_none();
                        *self.files.borrow_mut() = about.files.clone();
                        self.media.update(cx, |media, cx| media.refresh(cx));
                        self.take_rows(&about.below, cx);
                        self.about = Some(about);
                        self.take_text(text, cx);
                        self.is_own &= !is_restored;
                        if let Some(talks) = talks {
                            self.take_talks(talks, cx);
                        }
                    }
                    None => self.clear(cx),
                }
            }
        }
        if level_went {
            // It arrived, was refused or was taken back.
            self.ask_details_now(cx);
        }
        self.load_new_cover(cx);
        self.ask_address(cx);
        self.go_to_goal(cx);
    }

    /// An editor stored its text, which makes another edit of what waits. Nothing else is different.
    pub(super) fn read_publish(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        let read = self.copy.read(|store| {
            let edits = store.edits()?.into_iter();
            Ok(publish_of(edits.filter(|it| it.content == id).collect()))
        });
        if let Ok(Some(publish)) = read {
            self.publish = publish;
            cx.notify();
        }
    }

    /// The keyboard stays on the same content when something comes in above it.
    fn take_rows(&mut self, below: &[Content], cx: &mut Context<Self>) {
        let on = self.rows.get(self.row).map(|it| it.0);
        let mut old: HashMap<_, _> = std::mem::take(&mut self.rows).into_iter().collect();
        let rows = below.iter().take(header::MOST_BELOW).map(|it| {
            let known = old.remove(&it.id);
            (it.id, known.unwrap_or_else(|| cx.focus_handle()))
        });
        self.rows = rows.collect();
        self.lost.extend(old.into_values());
        let same = self.rows.iter().position(|it| Some(it.0) == on);
        self.row = same.unwrap_or(self.row.min(self.rows.len().saturating_sub(1)));
    }

    /// Work items changed, and links show their status.
    pub fn forget_titles(&mut self, cx: &mut Context<Self>) {
        self.titles.borrow_mut().clear();
        cx.notify();
    }

    /// Nothing of a page that someone may not see stays on the screen.
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.about = None;
        self.database = None;
        self.text = None;
        self.words = 0;
        // The keyboard can be on one of them.
        self.set_related(Vec::new(), cx);
        self.newer = None;
        self.clear_talks(cx);
        self.files.borrow_mut().clear();
        self.macros.set_text(None, cx);
        self.media.update(cx, |media, cx| media.clear(cx));
        self.reader
            .update(cx, |reader, cx| reader.show(Rc::new([]), cx));
    }

    fn take_text(&mut self, text: Option<Text>, cx: &mut Context<Self>) {
        // A copy that starts again has none for a while.
        let Some(mut text) = text else { return };
        // The copy can be behind what someone pressed a moment ago.
        for (_, local, done) in &self.ticking {
            tick_in_text(&mut text.doc, local, *done);
        }
        let Some(old) = &self.text else {
            return self.show_text(text, cx);
        };
        if old.version == text.version && old.doc == text.doc && old.title == text.title {
            self.newer = None;
            return;
        }
        if old.doc == text.doc && old.title == text.title {
            // Such as another status or owner, which makes a version too.
            self.text = Some(text);
            self.newer = None;
            return;
        }
        // Of what this person publishes, nothing is new when it arrives.
        let is_going = self.publish.as_ref().is_some_and(|it| {
            matches!(
                it.state,
                WikiState::Waiting | WikiState::Sending | WikiState::Asks
            )
        });
        let is_going = is_going || self.is_restoring();
        let is_own = std::mem::take(&mut self.is_own) || is_going;
        if is_own || old.version.is_none() && adf::same(&old.doc, &text.doc) {
            return self.show_text(text, cx);
        }
        // A comment puts its mark in the text without a new version, and moves no words.
        let is_same_version = old.version == text.version;
        let reader = self.reader.read(cx);
        let at_top = reader.list().logical_scroll_top().item_ix == 0;
        if is_same_version || at_top && reader.selection(cx).is_none() {
            return self.show_text(text, cx);
        }
        self.newer = Some(text);
    }

    fn show_text(&mut self, text: Text, cx: &mut Context<Self>) {
        // While an old version or the editor shows, a table of contents is about that one.
        if self.history.is_none() && self.editor.is_none() {
            self.macros.set_text(Some(&text.doc), cx);
        }
        self.newer = None;
        let marked = self.with_marks(&text.doc, cx);
        let blocks = self.blocks_of(&marked).into();
        self.reader.update(cx, |reader, cx| reader.show(blocks, cx));
        self.media.update(cx, |media, cx| {
            media.forget_lists(None);
            media.refresh(cx)
        });
        self.words = reading_time::words(&text.doc);
        self.text = Some(text);
        self.follow_heading(cx);
    }

    /// What it becomes is no news for who asked for it.
    fn is_restoring(&self) -> bool {
        let mut edits = self.version_edits.iter();
        edits.any(|it| it.step == RESTORE_VERSION && it.is_going())
    }

    /// The macros are about the text of the page again, after a preview.
    pub fn macros_of_page(&self, cx: &mut Context<Self>) {
        self.macros
            .set_text(self.text.as_ref().map(|it| &it.doc), cx);
    }

    /// A text of this page for the reading view.
    pub fn blocks_of(&self, doc: &Value) -> Vec<adf::Block> {
        let mut doc = doc.clone();
        if let Some(page) = self.address_by_id() {
            make_whole(&mut doc, &page, &self.site);
        }
        adf::read(&doc)
    }

    /// As this person published it, also before Confluence has it.
    pub fn shown_title(&self) -> Option<SharedString> {
        let title = self.text.as_ref().map(|it| it.title.clone());
        let title = title.filter(|it| !it.is_empty());
        let title = title.or_else(|| Some(self.about.as_ref()?.content.title.clone()));
        title.map(SharedString::from)
    }

    /// What didn't get published, with what this person published after it.
    pub fn text_of_publish(&self) -> Option<Text> {
        let layers = self.copy.read(|store| store.layers(self.id)).ok()??;
        let mut layers = layers.into_iter().rev();
        let layer = layers.find(|it| matches!(it.kind, LayerKind::Publish))?;
        Some(layer.text)
    }

    /// The main window can be what asked for this.
    pub(super) fn shell_later(
        &self,
        act: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        cx.defer(move |cx| _ = shell.update(cx, act));
    }

    pub fn has_words(&self, cx: &App) -> bool {
        !self.reader.read(cx).blocks().is_empty()
    }

    /// Whether someone changes the text here and has to publish that.
    pub fn is_edited(&self) -> bool {
        let is_live = self.about.as_ref().is_some_and(|it| it.content.live);
        self.editor.is_some() && !is_live
    }

    /// Whether there is a text for presenter mode, as it is now.
    pub fn can_present(&self, cx: &App) -> bool {
        let is_text = self.history.is_none() && self.database.is_none() && !self.is_edited();
        is_text && self.about.is_some() && self.has_words(cx)
    }

    /// What the text needs in presenter mode: no comments, and nothing for whoever reads alone.
    pub(super) fn around_presented(&self, cx: &Context<Self>) -> Rc<Around> {
        let around = around(
            &self.shell,
            self.place,
            &self.site,
            &self.copy,
            self.jira.clone(),
            &self.titles,
            &self.files,
            &self.media,
            cx,
        );
        Rc::new(Around {
            macros: Some(self.macros.clone()),
            beside: None,
            on_heading: None,
            ..around
        })
    }

    pub fn has_loaded(&self) -> bool {
        self.text.is_some()
    }

    /// The version on the screen, when the copy knows about a newer one without its text.
    pub fn is_behind(&self) -> bool {
        let at = |version: Option<Version>| version.map(|it| it.at);
        let content = self.about.as_ref().and_then(|it| at(it.content.version));
        let text = self.newer.as_ref().or(self.text.as_ref());
        self.publish.is_none() && text.is_some_and(|it| at(it.version) < content)
    }

    /// The time of the version on the screen.
    pub fn version_at(&self) -> Option<DateTime<Utc>> {
        Some(self.text.as_ref()?.version?.at)
    }

    /// Shows what someone else published to people who can't choose that, because it is presented.
    pub(super) fn take_newer(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.newer.take() {
            self.show_text(text, cx);
            cx.notify();
        }
    }

    /// Shows what someone else published. The block at the top of the window stays there.
    pub fn show_newer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.newer.take() {
            self.show_text(text, cx);
        }
        // The button that had it is gone.
        self.focus(cx).focus(window, cx);
        cx.notify();
    }

    /// The page isn't on the screen. It reads itself again when it is, but its macros are about other
    /// pages. They only remember that something changed.
    pub fn hear_hidden(&self, event: &WikiEvent, cx: &mut Context<Self>) {
        self.macros.hear(event, cx);
        if let (Some(database), WikiEvent::MadeEntry { .. }) = (&self.database, event) {
            database.update(cx, |it, cx| it.hear(event, cx));
        }
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        self.macros.hear(event, cx);
        if let Some(database) = &self.database {
            database.update(cx, |it, cx| it.hear(event, cx));
        }
        if let WikiEvent::Gone(ids) = event {
            self.drop_related(ids, cx);
        }
        let is_own = |ids: &[u64]| ids.contains(&self.id);
        let is_near = |ids: &[u64]| self.about.as_ref().is_some_and(|it| it.has_any(ids));
        if let WikiEvent::Made { .. } | WikiEvent::Tree(_) = event {
            // A link can go to a page that is there now.
            self.titles.borrow_mut().clear();
        }
        // A text can show a file of another page.
        match event {
            WikiEvent::Gone(ids) if !is_own(ids) => {
                self.media
                    .update(cx, |media, cx| media.others_gone(ids, cx));
            }
            WikiEvent::Changed(ids) if !is_own(ids) => {
                self.media
                    .update(cx, |media, cx| media.others_changed(ids, cx));
            }
            // Reading the page looks at every file again, also those of others.
            WikiEvent::Changed(ids) => {
                self.media
                    .update(cx, |media, _| media.forget_lists(Some(ids)));
            }
            _ => {}
        }
        match event {
            WikiEvent::Changed(ids) if is_own(ids) => {
                self.trouble = None;
                self.checked = Some(Utc::now());
                self.read(cx);
            }
            WikiEvent::Gone(ids) if is_own(ids) => {
                self.is_gone = true;
                self.trouble = None;
                self.clear(cx);
                if let Some(editor) = &self.editor {
                    editor.update(cx, |it, cx| it.page_is_gone(cx));
                }
                // Nor of its old versions.
                self.history = None;
            }
            // Only what this page says about its own edits.
            WikiEvent::Edits => self.read(cx),
            WikiEvent::CommentsLost(page, marks) if *page == self.id => match &self.editor {
                Some(editor) => {
                    editor.update(cx, |it, cx| it.say_lost(marks.clone(), None, cx));
                }
                None => {
                    let text = self
                        .copy
                        .read(|store| edit::lost_words(store, *page, marks));
                    if let Ok(Some(text)) = text {
                        self.say(text, cx);
                    }
                }
            },
            WikiEvent::Changed(ids) | WikiEvent::Gone(ids) if is_near(ids) => {
                self.read_some(false, cx);
            }
            WikiEvent::Changed(_) | WikiEvent::Gone(_) => self.titles.borrow_mut().clear(),
            WikiEvent::Tree(space) => {
                let content = self.about.as_ref().map(|it| &it.content);
                if content.is_none_or(|it| it.space == *space) {
                    self.read_some(self.text.is_none(), cx);
                }
            }
            WikiEvent::People | WikiEvent::Spaces => self.read_some(false, cx),
            WikiEvent::CantOpen(id, why) if *id == self.id => {
                self.trouble = Some(Trouble::Asked(why.clone()));
            }
            WikiEvent::SignIn => self.trouble = Some(Trouble::Asked(Asked::SignIn)),
            WikiEvent::Unreadable { .. } => self.trouble = Some(Trouble::Unread),
            _ => return self.details_hear(event, cx),
        }
        // The open text is the last one to hear what changed below it.
        let is_about_text = match event {
            WikiEvent::Changed(ids) => ids.contains(&self.id),
            WikiEvent::Edits => true,
            _ => false,
        };
        if is_about_text {
            self.tell_editor(cx);
            self.history_hears(cx);
        } else if let Some(editor) = self.editor.clone() {
            // Such as that what it is below is gone.
            editor.update(cx, |it, cx| {
                it.knows(self);
                cx.notify();
            });
        }
        if matches!(event, WikiEvent::Changed(ids) if ids.contains(&self.id)) {
            self.find_related(cx);
        }
        self.details_hear(event, cx);
        cx.notify();
    }

    /// Confluence has what was only here, by this id. An open editor just goes on.
    pub fn is_made(&mut self, id: u64, cx: &mut Context<Self>) {
        self.id = id;
        self.macros.is_made(id, cx);
        self.media.update(cx, |media, _| media.is_made(id));
        if let Some(editor) = &self.editor {
            editor.update(cx, |it, _| it.id = id);
        }
        self.read(cx);
        self.tell_editor(cx);
    }

    pub(super) fn tell_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |it, cx| it.hear(self, cx));
        }
    }

    /// Someone comes here by a link: to the top, or to a place in the text.
    pub fn start_at(&mut self, goal: Option<Goal>, cx: &mut Context<Self>) {
        self._waiting = None;
        self.leave_history(cx);
        // The link can go to something that is only in the new text.
        if let Some(text) = self.newer.take() {
            self.show_text(text, cx);
        }
        self.opens_live &= goal.is_none();
        self.goal = goal;
        self.go_to_place(ListOffset::default(), cx);
        self.go_to_goal(cx);
    }

    /// A comment or file can come a moment after the text.
    fn wait_for_goal(&mut self, cx: &mut Context<Self>) {
        if self._waiting.is_some() {
            return;
        }
        self._waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COMMENT_COMES).await;
            let _ = this.update(cx, |this: &mut PageView, cx| {
                let database = this.database.as_ref();
                let is_coming = database.is_some_and(|it| it.read(cx).is_coming());
                if is_coming && matches!(this.goal, Some(Goal::Entry(_))) {
                    // The entries come first, and then this starts again.
                    this._waiting = None;
                    return;
                }
                // Without its entries, nobody knows what is in it.
                let is_unknown = database.is_some_and(|it| !it.read(cx).has_entries());
                let text = match (this.goal.take(), &this.trouble) {
                    (None, _) => return,
                    (Some(Goal::File(_)), Some(_)) => "Jirst can't get that file now",
                    (Some(Goal::File(_)), None) => "That file isn't on this page",
                    (Some(Goal::Entry(_)), Some(_)) => "Jirst can't get that entry now",
                    (Some(Goal::Entry(_)), _) if is_unknown => "Jirst can't get that entry now",
                    (Some(Goal::Entry(_)), None) => "That entry isn't in this database",
                    (_, Some(_)) => "Jirst can't get that comment now",
                    (_, None) => "That comment isn't on this page",
                };
                this.say(text, cx);
            });
        }));
    }

    pub(super) fn say(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into().to_string();
        self.shell_later(move |shell, cx| shell.say(text, cx), cx);
    }

    fn go_to_goal(&mut self, cx: &mut Context<Self>) {
        if let Some(Goal::Entry(id)) = &self.goal {
            let id = id.clone();
            let database = self.database.as_ref();
            let is_there = database.is_some_and(|it| it.update(cx, |it, cx| it.go_to(&id, cx)));
            return match is_there {
                true => self.goal = None,
                false => self.wait_for_goal(cx),
            };
        }
        let (Some(goal), true) = (self.goal.clone(), self.text.is_some()) else {
            return;
        };
        let reader = self.reader.clone();
        match goal {
            Goal::Version(number) => {
                self.goal = None;
                if self.editor.is_none() {
                    self.open_history(Some(number), None, cx);
                } else {
                    self.say("Close the editor to look at an older version", cx);
                }
            }
            Goal::Heading(name) => {
                self.goal = None;
                if !reader.update(cx, |reader, cx| reader.scroll_to_heading(&name, cx)) {
                    self.say(
                        "The part that this link goes to isn't on the page any more",
                        cx,
                    );
                }
            }
            // It can be gone by now, and then this is still the page.
            Goal::Mention(account) => {
                self.goal = None;
                reader.update(cx, |reader, cx| reader.scroll_to_mention(&account, cx));
            }
            Goal::Task(account) => {
                self.goal = None;
                reader.update(cx, |reader, cx| reader.scroll_to_task(&account, cx));
            }
            Goal::Comment(id) => {
                if !self.go_to_comment(id, cx) {
                    return self.wait_for_goal(cx);
                }
                self.goal = None;
            }
            // Above.
            Goal::Entry(_) => {}
            Goal::File(id) => {
                let page = self.id;
                let files = self.copy.read(|store| store.files(page));
                let files = files.ok().flatten().unwrap_or_default();
                let Some(file) = files.into_iter().find(|it| it.id == id) else {
                    return self.wait_for_goal(cx);
                };
                self.goal = None;
                self.open_soon(file, cx);
            }
        }
    }

    /// Opens a file of this page over it, as when someone presses it in the text.
    pub(super) fn open_soon(&mut self, file: FileOf, cx: &mut Context<Self>) {
        self.opens_soon = Some(adf::Media {
            media_id: Some(file.media),
            name: Some(file.name.clone()),
            file: Some(adf::MediaFile {
                name: Some(file.name),
                size: None,
                kind: Some(file.kind),
                page: Some(self.id),
            }),
            ..adf::Media::default()
        });
        cx.notify();
    }

    /// Whether it is something with files, for its list.
    pub(super) fn can_have_files(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        content.is_some_and(|it| has_text(it.kind))
    }

    /// Not while someone writes: then files go in the text.
    pub(super) fn may_add_files(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        self.can_have_files() && self.editor.is_none() && content.is_some_and(may_add)
    }

    pub(super) fn show_files(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id.to_string();
        let go = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.go(Screen::Wiki(WikiScreen::PageFiles { id }), window, cx);
        };
        with_shell(&self.shell, go, window, cx);
    }

    pub(super) fn choose_files(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.choose_wiki_files(id, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn add_files(&self, files: RichTextEvent, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let may_add = self.may_add_files();
        let act =
            move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| match may_add {
                true => shell.add_wiki_files(id, files, window, cx),
                false => shell.inform(NOT_ALLOWED.into(), cx),
            };
        with_shell(&self.shell, act, window, cx);
    }

    /// The database, with what this page knows about it. It takes a window to make one.
    fn follow_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.about.as_ref().map(|it| it.content.kind);
        if kind != Some(Kind::Database) {
            self.database = None;
            return;
        }
        let database = match &self.database {
            Some(database) => database.clone(),
            None => {
                let database = DatabaseView::new(self, window, cx);
                self.database = Some(database.clone());
                let came = |this: &mut Self, _, cx: &mut Context<Self>| {
                    if matches!(this.goal, Some(Goal::Entry(_))) {
                        this.go_to_goal(cx);
                    }
                };
                cx.observe(&database, came).detach();
                // Someone who came by the keyboard is at the text that a page would have.
                if self.reader.focus_handle(cx).is_focused(window) {
                    self.focus(cx).focus(window, cx);
                }
                database
            }
        };
        let (title, url, trouble) = (self.shown_title(), self.url(), self.trouble.clone());
        database.update(cx, |it, cx| it.follow(title, url, trouble, cx));
    }

    /// What a press on the box of an action item does. `None` when this person can't tick here.
    fn ticks(&self, cx: &Context<Self>) -> Option<Rc<TickFn>> {
        let about = self.about.as_ref()?;
        // What nobody published has no action items in Confluence yet.
        let is_there = self.text.as_ref().is_some_and(|it| it.version.is_some());
        if !is_there || self.first.is_some() || about.target.no_change().is_some() {
            return None;
        }
        let page = cx.weak_entity();
        Some(Rc::new(move |at, _, cx| {
            let _ = page.update(cx, |page, cx| page.tick(at, cx));
        }))
    }

    /// It shows at once, so a second press takes it back, also before the copy has the first.
    pub(super) fn tick(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(text) = &self.text else { return };
        let task = adf::task_at(&text.doc, at).zip(adf::tick(&text.doc, at));
        let Some((task, doc)) = task else { return };
        let Some(local) = task.local else {
            return self.say(NO_ID, cx);
        };
        let text = Text {
            doc,
            ..text.clone()
        };
        // What someone else published still waits for "Show".
        let newer = self.newer.take();
        self.show_text(text, cx);
        self.newer = newer;
        cx.notify();
        self.presses += 1;
        let press = self.presses;
        self.ticking.push((press, local.clone(), !task.done));
        let (id, page) = (self.id, cx.weak_entity());
        let tick = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            let ticking = shell.tick_task((id, local), !task.done, &task.words, cx);
            let telling = cx.spawn(async move |_, cx| {
                let is_ticked = ticking.await;
                let _ = page.update(cx, |page, cx| {
                    page.ticking.retain(|it| it.0 != press);
                    if !is_ticked {
                        // It shows what the copy has.
                        page.read(cx);
                    }
                });
            });
            telling.detach();
        };
        self.shell_later(tick, cx);
    }

    fn follow_heading(&mut self, cx: &mut Context<Self>) {
        let now = self.reader.read(cx).heading_in_view();
        if now != self.heading {
            self.heading = now;
            self.outline_follows(cx);
            cx.notify();
        }
    }

    fn slots(
        &self,
        slots: &[Slot],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let drawn = slots.iter().map(|slot| slot(self, window, cx));
        drawn.collect::<Vec<_>>().into_iter().flatten().collect()
    }

    /// Over the text, so nothing moves when it comes.
    fn news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.newer.as_ref()?;
        let about = self.about.as_ref()?;
        let by = about.content.changed_by.as_deref();
        let who = match &about.changed_by {
            _ if by == Some(&self.me) => "You",
            Some(name) => name,
            None => "Someone",
        };
        let text = SharedString::from(format!("{who} changed this page"));
        let roles = cx.roles();
        let bar = h_flex()
            .id("page-changed")
            .role(Role::Group)
            .aria_label(text.clone())
            .test_support()
            .max_w_full()
            .occlude()
            .pl_3()
            .pr_1()
            .py_1()
            .gap_2()
            .rounded_md()
            .bg(roles.menu)
            .shadow(lifted_shadow(cx))
            .text_sm()
            // A screen reader says it when it comes.
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(LiveRegion::new("page-changed-said", text)),
            )
            .child(
                header::button("show-newer", "Show", cx).on_click(cx.listener(
                    |page, _, window, cx| {
                        page.show_newer(window, cx);
                    },
                )),
            );
        let row = h_flex().absolute().top_2().left_4().right_4();
        Some(row.justify_center().child(bar).into_any_element())
    }
}

/// What the text needs from the screen around it.
#[allow(
    clippy::too_many_arguments,
    reason = "each is another part of the window"
)]
fn around(
    shell: &WeakEntity<Shell>,
    place: Where,
    site: &SiteUrl,
    copy: &WikiCopy,
    jira: LocalCopy,
    titles: &Titles,
    files: &Rc<RefCell<HashMap<String, SharedString>>>,
    media: &Entity<PageMedia>,
    cx: &Context<PageView>,
) -> Around {
    let (page, opening) = (cx.weak_entity(), shell.clone());
    let open = move |open: &Open, window: &mut Window, cx: &mut App| {
        if let Some(link) = Link::of(open, place) {
            return with_shell(
                &opening,
                move |shell, window, cx| {
                    shell.follow_link(&link, super::links::How::Here, window, cx);
                },
                window,
                cx,
            );
        }
        if let Open::Media(pressed) = open {
            return open_file(&page, pressed, window, cx);
        }
        if let Open::Person(id) = open {
            return super::profile::open(id, window, cx);
        }
        if let Open::InGallery(pressed, all) = open {
            if let Some(page) = page.upgrade() {
                let media = page.read(cx).media.clone();
                let all = all.to_vec();
                media.update(cx, |media, cx| media.open(pressed, all, window, cx));
            }
            return;
        }
        if let Open::Comments(marks) = open {
            let _ = page.update(cx, |page, cx| page.open_marks(marks, cx));
            return;
        }
        // What Jirst can't show.
        let address = match open {
            Open::Browser(Some(url)) => Some(url.to_string()),
            _ => page
                .upgrade()
                .and_then(|it| it.read(cx).url())
                .map(String::from),
        };
        if let Some(address) = address {
            cx.open_url(&address);
        }
    };
    let beside = shell.clone();
    let heading = cx.weak_entity();
    let names = files.clone();
    let known = media.read(cx).known.clone();
    let about = known.clone();
    let (titles, site, copy) = (titles.clone(), site.clone(), copy.clone());
    let about_link = move |url: &str| {
        if let Some(known) = titles.borrow().get(url) {
            return known.clone();
        }
        let plain = |it: Content| Title {
            text: it.title,
            status: None,
        };
        let known = match permalink::read(url, &site) {
            SiteLink::Item(key) => {
                let store = jira.store.borrow();
                (store.as_ref().and_then(|it| title_of_item(it, &key)), false)
            }
            SiteLink::Content { id, .. } => {
                let content = copy.read(|store| store.content(id));
                (content.ok().flatten().flatten().map(plain), false)
            }
            SiteLink::ByTitle {
                space,
                title,
                posted: None,
                ..
            } => {
                let found = copy.read(|store| {
                    let spaces = store.spaces()?;
                    let space = spaces.iter().find(|it| it.key.eq_ignore_ascii_case(&space));
                    let Some(space) = space else {
                        return Ok((None, false));
                    };
                    match store.find_title(space.id, &title, None)? {
                        Some(id) => Ok((store.content(id)?, false)),
                        // Until everything is here, the page can still come.
                        None => Ok((None, store.is_copied()?)),
                    }
                });
                let (content, is_missing) = found.ok().flatten().unwrap_or_default();
                (content.map(plain), is_missing)
            }
            _ => (None, false),
        };
        titles.borrow_mut().insert(url.into(), known.clone());
        known
    };
    let about_link = Rc::new(about_link);
    let is_missing = about_link.clone();
    Around {
        open: Rc::new(open),
        beside: Some(Rc::new(move |open, how, window, cx| {
            if let Some(link) = Link::of(open, place) {
                with_shell(
                    &beside,
                    move |shell, window, cx| shell.link_beside(link, how, window, cx),
                    window,
                    cx,
                );
            }
        })),
        picture: Box::new(move |media, _| known.borrow_mut().look(media)),
        about_file: Box::new(move |media| about.borrow().about(media)),
        attachment: Box::new(move |id| names.borrow().get(id).map(|it| it.to_string())),
        title: Box::new(move |url| about_link(url).0),
        is_missing: Box::new(move |url| is_missing(url).1),
        has_new_files: true,
        has_page: Cell::new(true),
        on_heading: Some(Rc::new(move |name, window, cx| {
            let Some(page) = heading.upgrade() else {
                return;
            };
            let page = page.read(cx);
            let Some(url) = page.link(Some(name)).map(String::from) else {
                return;
            };
            let shell = page.shell.clone();
            with_shell(
                &shell,
                move |shell, _, cx| {
                    shell.copy_text(url, "Copied the link to the heading".into(), cx);
                },
                window,
                cx,
            );
        })),
        today: Box::new(|| Some(Local::now().date_naive())),
        has_profiles: true,
        ..Around::default()
    }
}

/// Opens a picture or file, with the others of the page around it.
fn open_file(page: &WeakEntity<PageView>, file: &adf::Media, window: &mut Window, cx: &mut App) {
    let Some(page) = page.upgrade() else { return };
    let page = page.read(cx);
    let around = adf::media_in(page.reader.read(cx).blocks());
    let around = around.into_iter().cloned().collect();
    let media = page.media.clone();
    media.update(cx, |media, cx| media.open(file, around, window, cx));
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The text knows it once it is drawn, and draws again when it changed.
        self.follow_heading(cx);
        if (self.edits_soon || self.publishes_soon) && self.text.is_some() {
            self.edits_soon = false;
            let publishes = std::mem::take(&mut self.publishes_soon);
            let this = cx.entity();
            window.defer(cx, move |window, cx| {
                this.update(cx, |this, cx| match publishes {
                    true => this.publish_draft(window, cx),
                    false => this.start_edit(window, cx),
                });
            });
        }
        if self.asks_soon && self.publish.is_some() {
            self.asks_soon = false;
            let this = cx.entity();
            window.defer(cx, move |window, cx| {
                this.update(cx, |this, cx| this.ask_about_publish(window, cx));
            });
        }
        if self.opens_live && self.text.is_some() {
            self.opens_live = false;
            let this = cx.weak_entity();
            // Once it is drawn, the editor knows where someone was.
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |this, cx| this.edit_live(window, cx));
            });
        }
        if let Some(file) = self.opens_soon.take() {
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| open_file(&this, &file, window, cx));
        }
        // Drawing the text says which pictures it needs, and that is after this.
        let media = self.media.downgrade();
        cx.defer(move |cx| {
            let _ = media.update(cx, |media, cx| media.load_drawn(cx));
        });
        let lost = std::mem::take(&mut self.lost);
        if lost.iter().any(|it| it.is_focused(window)) {
            let row = self.rows.get(self.row).map(|it| it.1.clone());
            row.unwrap_or_else(|| self.focus(cx)).focus(window, cx);
        }
        self.make_fields(window, cx);
        self.make_room_for_comments(window, cx);
        let lost = std::mem::take(&mut self.talks.lost);
        let has_lost = lost.iter().any(|it| it.is_focused(window));
        if self.has_lost_details(window, cx) || has_lost || self.has_lost_comments(window, cx) {
            let panel = self.talks.panel.as_ref();
            let panel = panel.filter(|_| self.can_have_comments());
            let focus = panel.map(|it| it.focus.clone());
            focus.unwrap_or_else(|| self.focus(cx)).focus(window, cx);
        }
        if let Some(details) = &mut self.details {
            let lost = std::mem::take(&mut details.lost);
            if lost.iter().any(|it| it.is_focused(window)) {
                details.focus.focus(window, cx);
            }
        }
        self.follow_database(window, cx);
        let roles = cx.roles();
        let (surface, line) = match self.place {
            Where::Main => (roles.page, roles.line),
            Where::Side => (roles.raised, roles.line),
        };
        let back = side_panel::back(self, window, cx);
        let crumbs = header::crumbs(self, window, cx);
        let actions = match self.editor.clone() {
            None => self.slots(ACTIONS, window, cx),
            Some(editor) => {
                let is_tight = self.is_tight();
                // What needs someone is a line in the editor.
                let publish = self.publish.as_ref();
                let is_going = publish.is_some_and(|it| !edit_bar::word_of(it).1);
                let way = edit_bar::way(publish, self.is_offline(cx));
                let mut bar = editor.update(cx, |editor, cx| {
                    editor.way = way;
                    (editor.is_tight, editor.is_going) = (is_tight, is_going);
                    let drawn = edit::BAR.iter().filter_map(|slot| slot(editor, window, cx));
                    drawn.collect::<Vec<_>>()
                });
                bar.extend(actions::more(self, window, cx));
                bar.extend(side_panel::buttons(self, window, cx));
                bar
            }
        };
        let top = h_flex()
            .flex_shrink_0()
            .h_10()
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(line)
            .children(back)
            .child(div().flex_1().min_w_0().child(crumbs))
            .children(actions);
        let side = match self.is_wide() {
            true if self.editor.is_some() => {
                // The text keeps its place. Two next to each other need the room.
                let compares = self.comparison(cx).is_some();
                let sets_up = self
                    .editor
                    .as_ref()
                    .is_some_and(|it| it.read(cx).form.is_some());
                let room = !compares && !sets_up && !self.slots(SIDE, window, cx).is_empty();
                // The line below the buttons for the text goes on over it.
                let editor = self.editor.as_ref().map(|it| it.read(cx));
                let tools = editor.filter(|it| matches!(it.shows, Shows::Editor));
                let tools = tools.map(|it| it.text.read(cx).tools_height());
                let below = tools.filter(|it| *it > px(0.));
                let below = below.map(|it| div().h(it).border_b_1().border_color(line));
                let room = room.then(|| div().w(outline::WIDTH).flex_none().children(below));
                let room = room.map(IntoElement::into_any_element);
                room.into_iter().collect()
            }
            // Those are about the page as it is now.
            true if self.history.is_some() => Vec::new(),
            // They share one place.
            true => self.slots(SIDE, window, cx).into_iter().take(1).collect(),
            false => Vec::new(),
        };
        let over = (!self.has_room_for_details())
            .then(|| {
                let details = details::panel(self, true, window, cx);
                details.or_else(|| inline::panel(self, true, window, cx))
            })
            .flatten();
        let part = |slots: &'static [Slot]| {
            let page = cx.entity();
            move |window: &mut Window, cx: &mut App| {
                let drawn = page.update(cx, |page, cx| page.slots(slots, window, cx));
                v_flex().children(drawn).into_any_element()
            }
        };
        let id = SharedString::from(format!("content-{}", self.id));
        let text = RichText::page(id, &self.reader, self.around.clone(), cx);
        let text = text.above(part(HEADER)).below(part(BELOW));
        let text = text.width(self.text_width()).on_tick(self.ticks(cx));
        let named = self.shown_title();
        let text = text.label(named.unwrap_or_else(|| self.kind().into()));
        let database = self.database.clone().map(|database| {
            // Its own rows scroll, so what is above them stays.
            let above = self.slots(HEADER, window, cx);
            let above = v_flex().flex_shrink_0().px_4().children(above);
            let below = div().flex_1().min_h_0().w_full().child(database);
            v_flex().size_full().child(above).child(below)
        });
        let text = match (&self.editor, &self.history) {
            _ if let Some(database) = database => database.into_any_element(),
            (Some(editor), _) => editor.clone().into_any_element(),
            (None, Some(history)) => history.clone().into_any_element(),
            (None, None) => text.into_any_element(),
        };
        let is_over = self.files_over && cx.has_active_drag();
        let drop_hint = is_over.then(|| {
            let text = match self.may_add_files() {
                true => DROP,
                false => NOT_ALLOWED,
            };
            new_files::drop_hint("drop-on-page", text, cx)
        });
        // An editor has no header, and someone has to see this.
        let refused = self
            .editor
            .as_ref()
            .and_then(|_| actions::refusals(self, window, cx));
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let title = self.shown_title();
        let label = match (self.place, title) {
            (_, None) => self.kind().into(),
            (Where::Main, Some(title)) => format!("{} {title}", self.kind()),
            (Where::Side, Some(title)) => format!("Side panel, {} {title}", self.kind()),
        };
        v_flex()
            .id(match self.place {
                Where::Main => "page",
                Where::Side => "side-page",
            })
            .track_focus(&self.root)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.press_at_rest(event, window, cx);
            }))
            .when(self.editor.is_some(), |it| {
                it.key_context(crate::shortcuts::PAGE_EDITOR)
            })
            .role(Role::Region)
            .aria_label(label)
            .test_support()
            .size_full()
            .bg(surface)
            .on_prepaint(move |bounds, window, _| {
                let was = width.replace(bounds.size.width);
                if was != bounds.size.width {
                    // What is at the side and how the row above looks depend on it.
                    let this = this.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            // While someone writes, files go in the text.
            .when(self.can_have_files() && self.editor.is_none(), |it| {
                it.on_drag_move(cx.listener(
                    |this, drag: &DragMoveEvent<ExternalPaths>, window, cx| {
                        let is_over = new_files::follow(drag, window, cx);
                        if this.files_over != is_over {
                            this.files_over = is_over;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(
                    |this, files: &ExternalPaths, window, cx| {
                        this.files_over = false;
                        let files = RichTextEvent::Files(files.paths().to_vec());
                        this.add_files(files, window, cx);
                    },
                ))
            })
            .child(
                LiveRegion::new("comments-heard", self.talks.heard.clone())
                    .absolute()
                    .size_0()
                    .overflow_hidden(),
            )
            .child(top)
            .children(refused.map(|it| div().px_3().pb_2().child(it)))
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(text)
                            .children(super::edit_bar::at_rest(self, window, cx))
                            .children(inline::on_selection(self, cx))
                            .children(
                                self.news(cx)
                                    .filter(|_| self.editor.is_none() && self.history.is_none()),
                            )
                            .children(drop_hint),
                    )
                    .children(side)
                    .children(over),
            )
    }
}

/// What a page says about its text that waits, from the edits of that page.
fn publish_of(mut edits: Vec<WikiEdit>) -> Option<WikiEdit> {
    edits.retain(|it| ["publish", "create", "make"].contains(&&*it.step));
    // The first one that waits for someone keeps the later ones from going.
    let needs_me = edits.iter().position(|it| edit_bar::word_of(it).1);
    match needs_me {
        Some(at) => Some(edits.swap_remove(at)),
        None => edits.pop(),
    }
}

/// What the palette can do with the page that someone reads.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);
    let mut all: Vec<(&str, IconName, Act)> = Vec::new();
    if pages.iter().any(|it| it.read(cx).has_newer()) {
        all.push((
            "Show the new version of this page",
            IconName::RefreshCw,
            |shell, window, cx| {
                let pages = shell.shown_pages().into_iter().flatten();
                let mut pages: Vec<_> = pages.filter(|it| it.read(cx).has_newer()).collect();
                let read = shell.read_page(window, cx);
                pages.sort_by_key(|it| Some(it) != read.as_ref());
                if let Some(page) = pages.first() {
                    page.update(cx, |page, cx| page.show_newer(window, cx));
                }
            },
        ));
    }
    // Something that Confluence doesn't have has no address.
    if pages.iter().any(|it| it.read(cx).url().is_some()) {
        all.push((
            "Copy link to this page",
            IconName::Link,
            |shell, window, cx| {
                let page = shell.read_page(window, cx);
                if let Some(url) = page.and_then(|it| it.read(cx).url()) {
                    shell.copy_text(url.into(), "Copied the link".into(), cx);
                }
            },
        ));
        all.push((
            "Open this page in the browser",
            IconName::ExternalLink,
            |shell, window, cx| {
                let page = shell.read_page(window, cx);
                if let Some(url) = page.and_then(|it| it.read(cx).url()) {
                    cx.open_url(url.as_str());
                }
            },
        ));
    }
    let commands = all.into_iter().map(|(name, icon, run)| Command {
        name: name.into(),
        icon,
        keys: None,
        run,
    });
    commands.collect()
}
