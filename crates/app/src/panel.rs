//! The work item panel: everything about one work item, from the local copy.
//!
//! The parts of it are in files of their own. This one has the layout, and knows what is open.

pub(crate) mod activity;
mod add;
mod agents;
pub(crate) mod attachments;
mod children;
mod comments;
mod description;
mod development;
mod editing;
mod fields;
mod history;
pub(crate) mod links;
pub mod menu;
mod parent;
mod people;
pub(crate) mod pictures;
mod pins;
mod related;
pub mod rich_text;
pub(crate) mod saving_all;
mod tables;
#[cfg(test)]
pub(crate) mod tests;
mod top;
pub(crate) mod viewer;
mod web_links;
mod worklog;

pub(crate) use activity::Tab;
pub(crate) use comments::is_pending;

pub use editing::InRow;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    env, mem,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, Keystroke, Pixels, Point, Render, Role, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    api::ApiError,
    ask::{Questions, Threads},
    details,
    development::PullRequest,
    duration::WorkTime,
    edits::{Person, WebLink, is_new, open_sprint},
    facts, files,
    forms::May,
    model::{RefKind, Reference, WorkItem},
    permalink::{self, SiteLink},
    search::{self, Part, Typed},
    session::Session,
    site::SiteUrl,
    store::{Store, StoreError, Viewed},
    sync::SyncEvent,
    wiki::{self, Life, macros::synced_source},
};
use serde_json::{Value, json};

use crate::{
    board::{
        BoardArea,
        card::{browse_url, shown_key},
    },
    edit::{
        comment::{CommentEditor, unfinished_description},
        levels,
        log_time::tracks_time,
        me,
        remove::{Closed, closed},
    },
    fields::Help,
    shell::{LocalCopy, Shell, ago},
    shortcuts::PANEL,
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, name, scroll_to},
    wiki::links::{How, Link, with_shell},
    wiki::{copy::WikiCopy, drafts::untitled},
};
use attachments::{Attachment, Looks, Transfer};
use children::Adding;
use comments::{Comment, Goal, Order};
use editing::Layout;
use fields::Field;
use history::{Asked, History};
use links::Linked;
use pictures::{Pictures, Unnamed};
use pins::{Dragged, Pins};
use rich_text::{Around, RichText, Source, Synced, Title};
use saving_all::SavingAll;
use tables::{Over, Tables};
use worklog::Entry;

const WIDTH: &str = "app.panel_width";
const FULL: &str = "app.panel_full";

pub const NARROWEST: Pixels = px(340.);
pub const WIDEST: Pixels = px(900.);
/// Below this, there is no room for a board next to the panel.
pub const SMALL_WINDOW: Pixels = px(900.);
/// From this width, the details are a column on the right.
const TWO_COLUMNS: Pixels = px(760.);
/// Someone who holds `J` goes past work items faster than Jira answers.
const REST: Duration = Duration::from_millis(100);
/// From then on, someone looked at it.
const VIEWED: Duration = Duration::from_millis(500);
/// How many rows of a list show at first, and how many more with every click.
const ROWS: usize = 20;

pub enum PanelEvent {
    /// Someone wants to close it.
    Close,
}

/// How far someone is in a work item. "Back" returns to it.
#[derive(Clone)]
struct View {
    id: u64,
    scroll: Point<Pixels>,
    attachments: usize,
    comments: usize,
    /// On the other tabs of the activity.
    activity: usize,
}

impl View {
    fn new(id: u64) -> View {
        View {
            id,
            scroll: Point::default(),
            attachments: ROWS,
            comments: ROWS,
            activity: ROWS,
        }
    }
}

/// The work items of a closed panel, to open them again as they were. The last one was open, and
/// "Back" goes to the ones before it.
pub struct Kept(Vec<View>);

impl Kept {
    /// The one that was open.
    pub fn item(&self) -> Option<u64> {
        Some(self.0.last()?.id)
    }
}

/// What the panel shows of a work item, read once for every version of it.
struct Content {
    item: WorkItem,
    description: Rc<[Block]>,
    /// The pinned ones come first.
    fields: Vec<Field>,
    /// The board and the field of its estimate, when it was read.
    estimate: Option<(String, String)>,
    /// The copy has no value for it.
    lacks_estimate: bool,
    /// The sprint it was in then.
    sprint: Option<u64>,
    pins: Pins,
    attachments: Vec<Attachment>,
    comments: Vec<Comment>,
    /// Whether a customer reads the comments. `None` when Jirst doesn't know.
    is_request: Option<bool>,
    /// What agents did, the newest change first.
    agents: Vec<agents::Shown>,
    entries: Vec<Entry>,
    created: Option<DateTime<Utc>>,
    /// Whether people can log time on it.
    tracks_time: bool,
    time: WorkTime,
    links: Vec<Linked>,
    web_links: Vec<WebLink>,
    /// Until sync knows, that is everything someone can do with what is theirs.
    may: May,
    /// How high its work type is: an epic is 1 and a sub-task -1.
    level: i64,
    /// Someone can give it another parent.
    can_move: bool,
    /// People on this site can watch work items.
    has_watchers: bool,
    /// This person can use the Confluence of the site.
    has_pages: bool,
    /// Nothing in it can change now.
    closed: Option<Closed>,
    /// The keys of the work items that its Atlassian project can come from.
    above: Vec<String>,
    /// When Jira said what someone can change, if it did.
    form_at: Option<DateTime<Utc>>,
    /// The fields that Jira shows, and when it said so.
    layout: Layout,
}

/// Where the synced blocks in a text come from, each looked up once until something changes.
#[derive(Clone)]
struct Sources {
    copy: LocalCopy,
    site: SiteUrl,
    known: Rc<RefCell<HashMap<String, Option<Rc<Source>>>>>,
    /// What links into the site go to, by address.
    titles: Rc<RefCell<HashMap<String, Option<Title>>>>,
    wiki: WikiCopy,
    /// What the copy of Confluence has behind an address.
    content: Rc<RefCell<HashMap<String, Option<PageAbout>>>>,
    /// What Confluence said about pages, by id. The local copy hears it a moment later.
    pages: Rc<RefCell<HashMap<String, Option<String>>>>,
}

/// A page that a work item links to.
#[derive(Clone)]
struct PageAbout {
    content: wiki::Content,
    /// Who changed it last.
    by: Option<String>,
}

impl PageAbout {
    fn read(url: &str, site: &SiteUrl, store: &wiki::Store) -> Result<Option<Self>, StoreError> {
        let id = match permalink::read(url, site) {
            SiteLink::Content { id, .. } => Some(id),
            SiteLink::ByTitle {
                space,
                title,
                posted,
                ..
            } => {
                let mut spaces = store.spaces()?.into_iter();
                let space = spaces.find(|it| it.key.eq_ignore_ascii_case(&space));
                match space {
                    Some(space) => store.find_title(space.id, &title, posted)?,
                    None => None,
                }
            }
            _ => None,
        };
        let content = id.map(|id| store.content(id)).transpose()?.flatten();
        let Some(content) = content.filter(|it| it.status != Life::Trashed) else {
            return Ok(None);
        };
        let by = content.changed_by.as_ref().map(|id| store.person(id));
        Ok(Some(PageAbout {
            by: by.transpose()?.flatten(),
            content,
        }))
    }
}

impl Sources {
    /// What the copy of Confluence knows about the page at this address.
    fn page(&self, url: &str) -> Option<PageAbout> {
        if let Some(known) = self.content.borrow().get(url) {
            return known.clone();
        }
        let read = |store: &wiki::Store| PageAbout::read(url, &self.site, store);
        let found = self.wiki.read(read).ok().flatten().flatten();
        self.content.borrow_mut().insert(url.into(), found.clone());
        found
    }

    /// What to show instead of an address: a work item in the local copy, or a page of this site.
    fn title(&self, url: &str) -> Option<Title> {
        if let Some(known) = self.titles.borrow().get(url) {
            return known.clone();
        }
        let find = || {
            if let Some(page) = self.page(url) {
                let text = untitled(&page.content.title).to_string();
                return Some(Title { text, status: None });
            }
            let store = self.copy.store.borrow();
            let store = store.as_ref()?;
            let link = permalink::read(url, &self.site);
            match &link {
                SiteLink::Item(key) => title_of_item(store, key),
                _ => {
                    let id = link.page()?.to_string();
                    let heard = self.pages.borrow().get(&id).cloned();
                    let text = heard.unwrap_or_else(|| store.page_title(&id).ok()?)?;
                    Some(Title { text, status: None })
                }
            }
        };
        let found = find();
        self.titles.borrow_mut().insert(url.into(), found.clone());
        found
    }

    fn of(&self, id: &str) -> Option<Rc<Source>> {
        if let Some(known) = self.known.borrow().get(id) {
            return known.clone();
        }
        let find = || {
            let of_item = || {
                let store = self.copy.store.borrow();
                let item = ItemSource::read(id, store.as_ref()?, &self.site);
                Some(Source::of_item(item.ok()??))
            };
            let of_page = || {
                let read = |store: &wiki::Store| synced_source(id, store, &self.site, None);
                Some(Source::of_page(self.wiki.read(read).ok()???))
            };
            Some(Rc::new(of_item().or_else(of_page)?))
        };
        let found = find();
        self.known.borrow_mut().insert(id.into(), found.clone());
        found
    }
}

/// The work item that has the source of a synced block, as another thread can read it.
pub(crate) struct ItemSource {
    id: u64,
    key: String,
    url: SharedString,
    document: Value,
}

impl ItemSource {
    pub fn read(id: &str, store: &Store, site: &SiteUrl) -> Result<Option<Self>, StoreError> {
        // Such a copy is never about a work item, also when the page is lost.
        if wiki::page_in(id).is_some() {
            return Ok(None);
        }
        let Some((item, document)) = store.synced_block(id)? else {
            return Ok(None);
        };
        Ok(store.key_of(item)?.map(|key| ItemSource {
            id: item,
            url: browse_url(site, &key),
            key,
            document,
        }))
    }
}

impl Source {
    pub fn of_item(it: ItemSource) -> Source {
        Source {
            url: (!is_new(it.id)).then_some(it.url),
            key: shown_key(&it.key),
            changed: None,
            may_edit: true,
            blocks: adf::read(&it.document).into(),
            document: it.document,
        }
    }
}

/// A work item in the place of its address.
pub(crate) fn title_of_item(store: &Store, key: &str) -> Option<Title> {
    let item = store.work_item(key).ok()??;
    let status = &item.fields["status"];
    let colour = match status["statusCategory"]["key"].as_str() {
        Some("done") => "green",
        Some("indeterminate") => "blue",
        _ => "neutral",
    };
    let name = status["name"].as_str();
    let summary = item.fields["summary"].as_str().unwrap_or_default();
    Some(Title {
        text: format!("{} {summary}", item.key).trim_end().into(),
        status: name.map(|name| (name.into(), colour)),
    })
}

/// The work item in the panel.
struct Open {
    view: View,
    /// Its key when it was read last.
    key: String,
    fields: editing::Fields,
    /// `None` when it is gone.
    content: Option<Content>,
    scroll: ScrollHandle,
    pictures: Rc<RefCell<Pictures>>,
    around: Rc<Around>,
    /// What is on its way from Jira. Going to another work item stops it, and nothing else does.
    loading: Vec<Task<()>>,
    /// Something isn't here because there was no connection.
    is_incomplete: bool,
    /// The search for a work item that someone pressed. Only the last press counts.
    going: Option<Task<()>>,
    /// The texts whose pictures Jira was asked about.
    asked: HashSet<Unnamed>,
    /// `None` until it is drawn.
    tables: Option<Tables>,
    /// Something changed that the tables show.
    is_stale: bool,
    over: Option<Over>,
    /// Listens to the list of columns.
    choosing: Option<Subscription>,
    /// Someone is adding a child item.
    adding: Option<Adding>,
    /// Its line just opened, and can be out of view.
    reveal_child: Rc<Cell<bool>>,
    /// The same for a file that someone just added.
    reveal_file: Rc<Cell<bool>>,
    /// Someone chose to see everything that agents did.
    all_agents: bool,
    has_asked_web: bool,
    has_asked_pull_requests: bool,
    /// Until Jira tells them, only how many there are is here.
    pull_requests: Vec<PullRequest>,
    /// The Confluence pages whose title was asked, by id.
    asked_pages: HashSet<String>,
    /// What Jira just answered, until sync stored it.
    heard_web: Option<Vec<WebLink>>,
    /// Also when Jira can't tell.
    has_asked_threads: bool,
    /// Why nobody knows which comments are replies.
    no_replies: Option<&'static str>,
    /// The local copy couldn't be read, so it isn't known whether the work item is there.
    is_unread: bool,
    /// The field for a new comment. Made when the panel is drawn.
    new_comment: Option<Entity<CommentEditor>>,
    /// The comments that someone is changing.
    changing: Vec<Entity<CommentEditor>>,
    /// Someone went there, so it has to come into view.
    shows: Option<Goal>,
    /// The tab of the activity that a link goes to, instead of the one someone chose.
    tab: Option<Tab>,
    /// Someone went to another tab, so the activity stays at least as high as the panel. With
    /// less on that tab, the tabs would move away from the pointer.
    keeps_room: bool,
    /// A little earlier than when it opened, because the clock of Jira can be behind.
    since: DateTime<Utc>,
    /// The comment or entry of the link that someone opened.
    goal: Option<Part>,
    history: Option<History>,
    asked_history: Asked,
    /// The long changes in the history that show all of their text.
    unfolded: HashSet<usize>,
    /// While someone writes the description.
    description: Option<description::Writing>,
    /// Someone wrote a description and didn't save it.
    has_draft: bool,
    /// Where what comes into view is.
    field_at: Rc<Cell<Bounds<Pixels>>>,
    /// The same as in the panel.
    covered: Pixels,
    _viewing: Task<()>,
}

impl Open {
    /// Scrolls to what just opened, once it is clear where that is.
    fn reveals(
        &self,
        reveal: &Rc<Cell<bool>>,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let (reveal, scroll) = (reveal.clone(), self.scroll.clone());
        let covered = self.covered;
        move |mut bounds, window, _| {
            if reveal.take() {
                bounds.size.height += covered;
                scroll_to(bounds, &scroll, window);
            }
        }
    }
}

pub struct Panel {
    copy: LocalCopy,
    sources: Sources,
    session: Session,
    /// It has the facts of all work items, which the lists here show.
    board_area: Entity<BoardArea>,
    /// It makes the changes.
    shell: WeakEntity<Shell>,
    /// Where the status and the assignee are, for the menus below them.
    status_at: Rc<Cell<Bounds<Pixels>>>,
    assignee_at: Rc<Cell<Bounds<Pixels>>>,
    /// The same for its "...".
    menu_at: Rc<Cell<Bounds<Pixels>>>,
    type_at: Rc<Cell<Bounds<Pixels>>>,
    /// And for the buttons that add something, the parent, and the columns of the tables.
    add_at: Rc<Cell<Bounds<Pixels>>>,
    existing_at: Rc<Cell<Bounds<Pixels>>>,
    parent_at: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) watchers_at: Rc<Cell<Bounds<Pixels>>>,
    columns_at: [Rc<Cell<Bounds<Pixels>>>; 2],
    /// `None` without sync. Then nothing can be asked.
    pub questions: Option<Arc<dyn Questions>>,
    /// Where "Download" saves.
    downloads: Option<PathBuf>,
    /// The fields of the site. `None` when they have to be read again.
    fields: Option<Vec<Reference>>,
    forms: editing::Forms,
    layouts: editing::Layouts,
    /// The work items that show their empty fields too.
    unfolded: HashSet<u64>,
    /// Summaries of new child items that aren't made yet, per parent.
    half_typed: HashMap<u64, String>,
    /// The pinned field in the hand.
    dragged: Option<Dragged>,
    open: Option<Open>,
    /// Where "Back" goes. The last one is the nearest.
    before: Vec<View>,
    /// What Jira said about which comment is a reply, per work item.
    threads: HashMap<u64, Threads>,
    order: Order,
    /// Of the activity.
    tab: Tab,
    is_oldest_first: bool,
    tabs_scroll: ScrollHandle,
    /// Per attachment.
    transfers: HashMap<String, Transfer>,
    looks: Looks,
    saving: Option<(u64, Entity<SavingAll>)>,
    /// While someone drags files over the window, whether they are over the panel.
    files_over: Option<bool>,
    width: Pixels,
    is_full: bool,
    /// Whether there is room for a second column. The main window knows.
    is_wide: bool,
    /// Without room at the top for what is in the menu too.
    is_narrow: bool,
    /// Whether the board fits next to it.
    has_room: bool,
    covered: Pixels,
    pub focus: FocusHandle,
    /// Until it is drawn for the first time.
    opened: Option<Instant>,
    _following: Subscription,
}

impl EventEmitter<PanelEvent> for Panel {}

/// Whether this key scrolls. An arrow goes as far as `line`.
pub(crate) fn scroll_with(scroll: &ScrollHandle, key: &Keystroke, line: Pixels) -> bool {
    // A bit of the last page stays in view.
    let page = scroll.bounds().size.height - line;
    let end = scroll.max_offset().y;
    let down = match key.key.as_str() {
        _ if key.modifiers.modified() => return false,
        "down" => line,
        "up" => -line,
        "pagedown" => page,
        "pageup" => -page,
        "end" => end,
        "home" => -end,
        _ => return false,
    };
    let mut offset = scroll.offset();
    offset.y = (offset.y - down).clamp(-end, Pixels::ZERO);
    scroll.set_offset(offset);
    true
}

impl Panel {
    pub fn new(
        session: Session,
        copy: LocalCopy,
        shell: WeakEntity<Shell>,
        board_area: Entity<BoardArea>,
        questions: Option<Arc<dyn Questions>>,
        wiki: WikiCopy,
        cx: &mut Context<Self>,
    ) -> Panel {
        let setting = |name: &str| {
            let copy = copy.store.borrow();
            copy.as_ref()?.setting(name).ok()?
        };
        let width = setting(WIDTH).and_then(|width| width.parse().ok());
        let width = px(width.unwrap_or(400.)).clamp(NARROWEST, WIDEST);
        let is_full = setting(FULL).as_deref() == Some("true");
        let order = Order::read(setting(comments::ORDER));
        let tab = Tab::read(setting(activity::TAB));
        let is_oldest_first = setting(activity::OLDEST_FIRST).as_deref() == Some("true");
        let looks = Looks::read(setting);
        let following = cx.observe(&board_area, |this, area, cx| {
            let Some(id) = this.item() else { return };
            // Its cards and the list of sprints can come later than the work item.
            if let Some(open) = &mut this.open {
                open.is_stale = true;
            }
            let area = area.read(cx);
            let is_other = this.content().is_some_and(|it| {
                let sprint = area.names().and_then(|names| open_sprint(&it.item, names));
                it.estimate != area.estimate_of(id) || it.sprint != sprint
            });
            match is_other {
                true => this.read(cx),
                false => cx.notify(),
            }
        });
        let sources = Sources {
            copy: copy.clone(),
            site: session.credentials.site.clone(),
            known: Rc::default(),
            titles: Rc::default(),
            wiki,
            content: Rc::default(),
            pages: Rc::default(),
        };
        Panel {
            session,
            shell,
            status_at: Rc::default(),
            assignee_at: Rc::default(),
            menu_at: Rc::default(),
            type_at: Rc::default(),
            add_at: Rc::default(),
            existing_at: Rc::default(),
            parent_at: Rc::default(),
            watchers_at: Rc::default(),
            columns_at: Default::default(),
            questions,
            downloads: files::downloads(),
            fields: None,
            forms: HashMap::new(),
            layouts: HashMap::new(),
            unfolded: HashSet::new(),
            half_typed: HashMap::new(),
            dragged: None,
            open: None,
            before: Vec::new(),
            threads: HashMap::new(),
            order,
            tab,
            is_oldest_first,
            tabs_scroll: ScrollHandle::new(),
            transfers: HashMap::new(),
            looks,
            saving: None,
            files_over: None,
            width,
            is_full,
            is_wide: false,
            is_narrow: false,
            has_room: true,
            covered: px(0.),
            focus: cx.focus_handle(),
            opened: None,
            _following: following,
            board_area,
            sources,
            copy,
        }
    }

    /// Any work item can have the source of a synced block that shows here.
    fn look_up_again(&self, cx: &mut Context<Self>) {
        let was = std::mem::take(&mut *self.sources.known.borrow_mut());
        let titles = std::mem::take(&mut *self.sources.titles.borrow_mut());
        if !was.is_empty() || !titles.is_empty() {
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn known_pages(&self) -> usize {
        self.sources.content.borrow().len()
    }

    /// The copy of Confluence has other pages, or other titles.
    pub fn forget_pages(&self, cx: &mut Context<Self>) {
        self.sources.known.borrow_mut().clear();
        self.sources.content.borrow_mut().clear();
        self.sources.titles.borrow_mut().clear();
        cx.notify();
    }

    /// Shows a work item, as someone chose it outside the panel.
    pub fn open(&mut self, id: u64, cx: &mut Context<Self>) {
        self.before.clear();
        if self.item() == Some(id) {
            // "Back" may have to go.
            return cx.notify();
        }
        self.show(View::new(id), cx);
    }

    /// Goes to a work item from the one that is open.
    pub fn go_to(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(open) = self.open.as_ref().filter(|open| open.view.id != id) {
            let mut view = open.view.clone();
            view.scroll = open.scroll.offset();
            self.before.push(view);
            self.show(View::new(id), cx);
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.open.is_some() && !self.before.is_empty()
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if self.open.is_some()
            && let Some(view) = self.before.pop()
        {
            self.show(view, cx);
        }
    }

    /// The id of the work item that is open.
    pub fn item(&self) -> Option<u64> {
        Some(self.open.as_ref()?.view.id)
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.finish(cx);
        self.open = None;
        self.before.clear();
        cx.notify();
    }

    /// Closes it for something else in its place.
    pub fn put_away(&mut self, cx: &mut Context<Self>) -> Option<Kept> {
        let open = self.open.as_ref()?;
        let mut view = open.view.clone();
        view.scroll = open.scroll.offset();
        let mut views = mem::take(&mut self.before);
        views.push(view);
        self.close(cx);
        Some(Kept(views))
    }

    /// Opens again what was put away. `id_now` knows what became of a work item, and which are gone.
    pub fn take_back(
        &mut self,
        kept: Kept,
        id_now: impl Fn(u64) -> Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let mut views = kept.0;
        let open = views.pop().and_then(|mut view| {
            view.id = id_now(view.id)?;
            Some(view)
        });
        let Some(open) = open else { return };
        self.before = views;
        self.before.retain_mut(|view| match id_now(view.id) {
            Some(id) => {
                view.id = id;
                true
            }
            None => false,
        });
        self.show(open, cx);
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether it takes the room of the board too.
    pub fn is_full(&self) -> bool {
        self.is_full
    }

    /// Someone dragged its edge.
    pub fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width.round();
        if width != self.width {
            self.width = width;
            self.remember(WIDTH, &f32::from(width).to_string());
            cx.notify();
        }
    }

    fn toggle_full(&mut self, cx: &mut Context<Self>) {
        self.is_full = !self.is_full;
        self.remember(FULL, &self.is_full.to_string());
        cx.notify();
    }

    /// The main window says how much room there is, just before it draws the panel. Something is
    /// over the bottom of it, as high as `covered`.
    pub fn fits(&mut self, width: Pixels, has_room: bool, covered: Pixels) {
        self.covered = covered;
        if let Some(open) = &mut self.open {
            open.covered = covered;
        }
        self.is_wide = width >= TWO_COLUMNS;
        self.is_narrow = width < px(400.);
        self.has_room = has_room;
    }

    /// Without it, only the next start is different.
    fn remember(&self, setting: &str, value: &str) {
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            let _ = store.set_setting(setting, value);
        }
    }

    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.finish(cx);
        self.opened = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        let pictures = Rc::new(RefCell::new(Pictures::default()));
        let scroll = ScrollHandle::new();
        scroll.set_offset(view.scroll);
        let (looking, behind) = (pictures.clone(), pictures.clone());
        let panel = cx.weak_entity();
        self.sources.known.borrow_mut().clear();
        self.sources.titles.borrow_mut().clear();
        self.sources.content.borrow_mut().clear();
        let sources = self.sources.clone();
        let titles = self.sources.clone();
        let around = Around {
            picture: Box::new(move |media, _| looking.borrow().of(media)),
            open: Rc::new(move |to, window, cx| {
                let _ = panel.update(cx, |panel, cx| panel.follow(to, window, cx));
            }),
            attachment: Box::new(move |id| behind.borrow().attachment_of(id)),
            synced: Box::new(move |id, _| sources.of(id).map_or(Synced::Missing, Synced::There)),
            title: Box::new(move |url| titles.title(url)),
            has_page: Cell::new(false),
            ..Around::default()
        };
        let item = Viewed::Item(view.id);
        let has_draft = unfinished_description(&self.copy, view.id).is_some();
        let viewing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VIEWED).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(store) = this.copy.store.borrow_mut().as_mut() {
                    // Without it, only the palette and the page For you miss one.
                    let _ = store.view(&item, Utc::now());
                }
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.tell_for_you(cx);
                    shell.notices_changed(cx);
                });
            });
        });
        self.open = Some(Open {
            view,
            key: String::new(),
            fields: editing::Fields::default(),
            content: None,
            scroll,
            pictures,
            around: Rc::new(around),
            loading: Vec::new(),
            is_incomplete: false,
            going: None,
            asked: HashSet::new(),
            tables: None,
            is_stale: true,
            over: None,
            choosing: None,
            adding: None,
            reveal_child: Rc::default(),
            reveal_file: Rc::default(),
            all_agents: false,
            has_asked_web: false,
            has_asked_pull_requests: false,
            pull_requests: Vec::new(),
            asked_pages: HashSet::new(),
            heard_web: None,
            has_asked_threads: false,
            no_replies: None,
            is_unread: false,
            new_comment: None,
            changing: Vec::new(),
            description: None,
            has_draft,
            field_at: Rc::default(),
            covered: self.covered,
            shows: None,
            goal: None,
            tab: None,
            keeps_room: false,
            since: Utc::now() - TimeDelta::minutes(1),
            history: None,
            asked_history: Asked::Not,
            unfolded: HashSet::new(),
            _viewing: viewing,
        });
        self.read_threads();
        self.read(cx);
    }

    /// Reads the open work item from the local copy, and gets what isn't in there.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.item() else { return };
        let content = self.try_read(id, cx);
        let Some(open) = &mut self.open else { return };
        open.is_unread = content.is_err();
        open.around.has_page.set(!is_new(id));
        // What is here stays.
        let Ok(mut content) = content else {
            return cx.notify();
        };
        if let Some(content) = &content {
            open.key.clone_from(&content.item.key);
        }
        if let (Some(now), Some(before)) = (&mut content, &open.content) {
            comments::keep_threads(&mut now.comments, &before.comments);
        }
        open.content = content;
        open.is_stale = true;
        self.follow_description(cx);
        self.place_fields(cx);
        self.finish_hidden(cx);
        self.follow_comments(cx);
        self.load(cx);
        self.ask_history(cx);
        self.ask_form(cx);
        self.ask_layout(cx);
        self.ask_estimate(cx);
        self.ask_web_links(cx);
        self.ask_pull_requests(cx);
        self.ask_pages(cx);
        cx.notify();
    }

    fn try_read(&mut self, id: u64, cx: &App) -> Result<Option<Content>, StoreError> {
        let copy = self.copy.store.borrow();
        let Some(store) = copy.as_ref() else {
            return Err(StoreError::Damaged);
        };
        let item = match store.key_of(id)? {
            Some(key) => store.work_item(&key)?,
            None => None,
        };
        let Some(mut item) = item else {
            return Ok(None);
        };
        let comments = item.fields.pointer_mut("/comment/comments");
        let comments = comments.map(Value::take).unwrap_or_default();
        let entries = item.fields.pointer_mut("/worklog/worklogs");
        let entries = entries.map(Value::take).unwrap_or_default();
        if self.fields.is_none() {
            self.fields = Some(store.references(RefKind::Field)?);
        }
        let site = self.fields.as_deref().unwrap_or_default();
        let closed = closed(&item, &store.edits()?);
        let is_open = closed.is_none();
        let form = self.form_of(store, &item);
        let place = self.place(&item, None, Help::for_texts(&self.copy), cx);
        let may = place.as_ref().and_then(|it| store.may(&it.space).ok()?);
        let may = may.unwrap_or_else(|| May {
            edit_all_comments: false,
            delete_all_comments: false,
            delete_all_attachments: false,
            edit_all_entries: false,
            delete_all_entries: false,
            ..May::everything()
        });
        let may = match is_open {
            true => may,
            // Looking is still fine.
            false => May {
                see_development: may.see_development,
                ..May::default()
            },
        };
        let heard = self.open.as_ref().and_then(|open| open.heard_web.as_ref());
        let web_links = match heard {
            Some(all) => store.web_links_in(id, all)?,
            None => store.web_links(id)?,
        };
        let levels = levels(&store.references(RefKind::WorkType)?);
        let level = item.fields["issuetype"]["id"].as_str();
        let level = level
            .and_then(|kind| levels.get(kind).copied())
            .unwrap_or(0);
        let has_field = match self.form_of(store, &item) {
            Some(form) => form.fields.iter().any(|it| it.id == "parent"),
            None => true,
        };
        let can_move = may.edit && has_field && levels.values().any(|it| *it == level + 1);
        let board_area = self.board_area.read(cx);
        let estimate = board_area.estimate_of(id);
        let told = self.open.as_ref().and_then(|open| open.fields.estimate);
        // Time is in every work item.
        let missing = estimate.as_ref().map(|(_, field)| field);
        let missing =
            missing.filter(|it| !it.starts_with("time") && item.fields[it.as_str()].is_null());
        let lacks_estimate = missing.is_some();
        if let (Some(field), Some(told)) = (missing, told) {
            item.fields[field] = json!(told);
        }
        let layout = Layout::of(store, &self.layouts, &item, site);
        let pins = Pins::of(store, &item, || match layout.fields {
            // Jira pins nothing by itself.
            Some(_) => Vec::new(),
            None => {
                details::pinned_at_first(site, estimate.as_ref().map(|(_, field)| field.as_str()))
            }
        });
        let (above, project_above) = project_above(store, site, &item)?;
        let rules = fields::Rules {
            form: match &form {
                Some(form) if is_open => &form.fields,
                _ => &[],
            },
            may: may.clone(),
            estimate: estimate.clone(),
            place: place.as_ref(),
            names: board_area.names(),
            project_above,
        };
        let mut comments = comments::read(comments);
        let me = &self.session.account;
        let agents = agents::read(&item, &comments, me, board_area);
        let edits = store.edits()?;
        let mut all_fields = fields::read(&item, site, rules);
        if let Some(layout) = &layout.fields {
            all_fields = fields::arrange(all_fields, layout, site);
        }
        let names = board_area.names();
        agents::into_fields(&mut all_fields, &agents, &edits, id, me, names, cx);
        let mut entries = worklog::read(entries);
        entries.extend(worklog::refused(&edits, id, &self.session.account));
        comments.extend(comments::refused(edits, id, &self.session.account));
        Ok(Some(Content {
            form_at: form.as_ref().map(|form| form.at),
            layout,
            description: adf::read(&item.fields["description"]).into(),
            fields: pins.sort(all_fields),
            pins,
            estimate,
            lacks_estimate,
            sprint: board_area
                .names()
                .and_then(|names| open_sprint(&item, names)),
            attachments: attachments::read(&item.fields["attachment"]),
            comments,
            agents,
            entries,
            created: time_of(&item.fields["created"]),
            tracks_time: tracks_time(store, &item),
            time: store.work_time()?,
            links: links::read(&item.fields["issuelinks"]),
            web_links,
            may,
            level,
            can_move,
            has_watchers: store.has_watchers()?,
            has_pages: store.has_confluence()?,
            is_request: store.is_request(&item)?,
            closed,
            above,
            item,
        }))
    }

    pub fn on_sync(&mut self, event: &SyncEvent, cx: &mut Context<Self>) {
        if matches!(event, SyncEvent::WorkItemsChanged { .. }) {
            self.look_up_again(cx);
        }
        // The local copy has something newer than what Jira answered.
        let is_news = match (event, &self.open) {
            (SyncEvent::WorkItemsChanged { keys }, Some(open)) => keys.contains(&open.key),
            _ => false,
        };
        if is_news
            && let Some(open) = &mut self.open
            && open.heard_web.take().is_some()
        {
            self.read(cx);
        }
        let Some(open) = &self.open else {
            if matches!(event, SyncEvent::ReferencesChanged) {
                self.fields = None;
            }
            return;
        };
        match event {
            SyncEvent::ReferencesChanged => {
                self.fields = None;
                self.read(cx);
            }
            SyncEvent::WorkItemsChanged { keys } => {
                let inherits = open
                    .content
                    .as_ref()
                    .is_some_and(|it| it.above.iter().any(|key| keys.contains(key)));
                let has_moved = || {
                    let copy = self.copy.store.borrow();
                    let key = copy.as_ref().map(|store| store.key_of(open.view.id));
                    matches!(key, Some(Ok(key)) if key.as_ref() != Some(&open.key))
                };
                if keys.contains(&open.key) || inherits || has_moved() {
                    self.ask_estimate_again();
                    self.read(cx);
                }
            }
            SyncEvent::Synced { .. }
                if open.is_incomplete || matches!(open.asked_history, Asked::Failed(_, true)) =>
            {
                self.load(cx);
                self.ask_history(cx);
                self.ask_form(cx);
                self.ask_layout(cx);
                self.ask_web_links(cx);
                self.ask_pull_requests(cx);
            }
            _ => {}
        }
    }

    /// Jira gave a new work item its real id, and everything here goes on with that.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        for view in self.before.iter_mut().filter(|view| view.id == was) {
            view.id = id;
        }
        if let Some(text) = self.half_typed.remove(&was) {
            self.half_typed.insert(id, text);
        }
        if let Some(open) = self.open.as_mut().filter(|open| open.view.id == was) {
            open.view.id = id;
            for field in open.new_comment.iter().chain(&open.changing) {
                field.update(cx, |field, cx| field.is_real(id, cx));
            }
            self.read(cx);
        }
    }

    /// Shows what this person changed.
    pub fn show_changes(&mut self, item: u64, cx: &mut Context<Self>) {
        self.look_up_again(cx);
        if self.item() == Some(item) {
            self.ask_estimate_again();
            self.read(cx);
        }
    }

    /// Where something opens that a key asked for.
    pub fn spot(&self) -> Point<Pixels> {
        below(&self.status_at)
    }

    /// A value that opens a menu to change it. Its text stays in line with what is around it.
    fn choice(
        &self,
        id: &'static str,
        label: String,
        place: &Rc<Cell<Bounds<Pixels>>>,
        choose: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        value: impl IntoElement,
    ) -> AnyElement {
        let (shell, item) = (self.shell.clone(), self.item());
        let (place, at) = (place.clone(), place.clone());
        let button = Button::new(id)
            .ghost()
            .small()
            .accessibility_label(label)
            .max_w_full()
            .child(value)
            .child(Icon::new(IconName::ChevronDown).xsmall().flex_shrink_0())
            .on_click(move |_, window, cx| {
                let at = below(&at);
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(item) = item {
                        shell.choose_at(at, choose, item, window, cx);
                    }
                });
            });
        h_flex()
            .mx(px(-8.))
            .min_w_0()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(button)
            .into_any_element()
    }

    /// Whether this key scrolls.
    fn scroll_with(&self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let open = self.open.as_ref();
        let scrolls = open.is_some_and(|open| scroll_with(&open.scroll, key, px(60.)));
        if scrolls {
            cx.notify();
        }
        scrolls
    }

    /// Who is signed in.
    fn me(&self) -> Person {
        me(&self.session)
    }

    fn content(&self) -> Option<&Content> {
        self.open.as_ref()?.content.as_ref()
    }

    fn url(&self) -> SharedString {
        let key = self.open.as_ref().map_or("", |open| &open.key);
        browse_url(&self.session.credentials.site, key)
    }

    /// Does what a press on something in a text asks for.
    fn follow(&mut self, to: &rich_text::Open, window: &mut Window, cx: &mut Context<Self>) {
        match to {
            // A work item has no comments on its words.
            // Only a page has these.
            rich_text::Open::Comments(_) | rich_text::Open::Person(_) => {}
            rich_text::Open::Browser(url) => cx.open_url(url.as_ref().unwrap_or(&self.url())),
            rich_text::Open::Media(media) | rich_text::Open::InGallery(media, _) => {
                self.open_media(media, window, cx)
            }
            rich_text::Open::Link(url) | rich_text::Open::FalseLink(url) => {
                match search::read(url, &self.session.credentials.site) {
                    Typed::Key(key, part) => self.open_key(key, part, url.clone(), window, cx),
                    _ => {
                        let is_false = matches!(to, rich_text::Open::FalseLink(_));
                        let link = Link::new(url.clone(), is_false);
                        // It looks at this panel, which is busy now.
                        with_shell(
                            &self.shell,
                            move |shell, window, cx| {
                                shell.follow_link(&link, How::Here, window, cx)
                            },
                            window,
                            cx,
                        );
                    }
                }
            }
        }
    }

    /// Opens the work item with this key here, or its page when it isn't in the local copy.
    /// `part` is the comment or entry that a link goes to.
    fn open_key(
        &mut self,
        key: String,
        part: Option<Part>,
        url: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.upgrade();
        let how = shell.and_then(|it| it.update(cx, |it, _| it.asks_for_tab()));
        let here = |panel: &Self| {
            let copy = panel.copy.store.borrow();
            let item = copy.as_ref()?.work_item(&key).ok()?;
            item.map(|item| item.id)
        };
        if let Some(id) = here(self) {
            let Some(how) = how else {
                return self.go_to_both(id, part, cx);
            };
            let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.open_item_tab(id, part, how, window, cx);
            };
            return with_shell(&self.shell, open, window, cx);
        }
        // It can be the key it had before it moved to another space.
        let asking = self.ask(move |questions| questions.find_key(&key), cx);
        let looking = cx.spawn(async move |this, cx| {
            let found = asking.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let copy = this.copy.store.borrow();
                let has = |id: &u64| {
                    let key = copy.as_ref().map(|store| store.key_of(*id));
                    matches!(key, Some(Ok(Some(_))))
                };
                let found = found.filter(has);
                drop(copy);
                match found {
                    Some(id) => this.go_to_both(id, part, cx),
                    None => cx.open_url(&url),
                }
            });
        });
        // Not with someone who went elsewhere in the meantime.
        if let Some(open) = &mut self.open {
            open.going = Some(looking);
        }
    }

    fn go_to_both(&mut self, id: u64, part: Option<Part>, cx: &mut Context<Self>) {
        self.go_to(id, cx);
        if let Some(part) = part {
            self.go_to_part(part, cx);
        }
    }

    /// Puts the link to a comment or an entry on the clipboard.
    fn copy_link(&self, part: &Part, cx: &mut Context<Self>) {
        let link = part.link(&self.url());
        let said = match part {
            Part::Comment(_) => "Copied the link to the comment",
            Part::Entry(_) => "Copied the link to the logged time",
        };
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.copy_text(link, said.into(), cx));
    }

    /// Asks Jira something, away from the screen.
    fn ask<T: Send + 'static>(
        &self,
        question: impl FnOnce(&dyn Questions) -> Result<T, ApiError> + Send + 'static,
        cx: &App,
    ) -> Task<Result<T, ApiError>> {
        let questions = self.questions.clone();
        cx.background_spawn(async move {
            let questions = questions.ok_or(ApiError::Offline)?;
            question(&*questions)
        })
    }

    fn text(&self, id: impl Into<SharedString>, blocks: &Rc<[Block]>) -> Option<RichText> {
        let around = self.open.as_ref()?.around.clone();
        Some(RichText::new(id.into(), blocks.clone(), around))
    }

    /// The room at both sides of what is in the panel.
    fn margin(&self) -> Pixels {
        px(if self.is_wide { 24. } else { 16. })
    }

    /// Lines longer than this don't read well.
    fn centred(&self, inside: Div) -> Div {
        div().w_full().max_w(px(1080.)).mx_auto().child(inside)
    }

    /// Instead of a work item that isn't here.
    fn nothing(&self, is_unread: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, why) = match is_unread {
            true => (
                "Jirst can't read this work item",
                "Something is wrong with the copy on this computer.",
            ),
            false => (
                "This work item is gone",
                "Someone deleted it, or you can't see it any more.",
            ),
        };
        let button = match is_unread {
            true => Button::new("read-again")
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            false => Button::new("close-gone")
                .label("Close")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close))),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(why));
        Empty::new()
            .header(header)
            .content(EmptyContent::new().child(button))
    }

    fn body(
        &self,
        open: &Open,
        content: &Content,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = &content.item.fields;
        let status = &fields["status"];
        let lozenge = status["name"].as_str().map(|name| {
            let category = StatusCategory::of(status["statusCategory"]["key"].as_str());
            let lozenge = Lozenge::new(name.to_string(), category);
            let label = format!("Status: {name}");
            let choose = Shell::choose_status;
            match content.closed {
                Some(_) => h_flex().child(lozenge).into_any_element(),
                None => self.choice("status", label, &self.status_at, choose, lozenge),
            }
        });
        let (id, shell) = (open.view.id, self.shell.clone());
        let tab = self.looking().tab;
        let lists = (tab.has_comments(), tab.has_entries() && content.tracks_time);
        let troubles = shell.update(cx, |shell, cx| shell.troubles(id, lists, cx));
        let not_there = shell.update(cx, |shell, cx| shell.not_in_jira_line(id, cx));
        let closed = shell.update(cx, |shell, cx| shell.closed_line(id, cx));
        let may_add = content.closed.is_none();
        let head = v_flex()
            .gap_2()
            .children(closed.ok().flatten())
            .child(self.summary(open, content, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(lozenge)
                    .children(agents::now(content, cx)),
            )
            .children(may_add.then(|| add::render(self, content, cx)))
            .children(troubles.ok().flatten())
            .children(not_there.ok().flatten());
        let main = v_flex()
            .gap_6()
            .child(head)
            .child(self.description(open, content, cx))
            .children(fields::texts(self, open, content, window, cx))
            .children(self.attachments(open, content, cx))
            .children(children::render(self, open, cx))
            .children(links::render(self, open, cx))
            .children(web_links::render(self, open, cx))
            .children(development::render(self, content, cx))
            .children(agents::render(open, content, cx));
        let details =
            part("Details", None, cx).child(fields::render(self, open, content, window, cx));
        let comments = activity::render(self, open, content, cx);
        let inside = match self.is_wide {
            true => h_flex()
                .items_start()
                .gap_8()
                .child(main.flex_1().min_w_0().children(comments))
                .child(div().w(px(320.)).flex_shrink_0().child(details)),
            false => main.child(details).children(comments),
        };
        let body = div()
            // What is unfolded in a text belongs to this work item.
            .id(("work-item", content.item.id))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&open.scroll);
        self.takes_fields(body, cx)
            .child(
                div()
                    .px(self.margin())
                    .pt_2()
                    .pb(px(24.) + self.covered)
                    .child(self.centred(inside)),
            )
            .into_any_element()
    }
}

/// Just below this.
fn below(place: &Cell<Bounds<Pixels>>) -> Point<Pixels> {
    place.get().bottom_left() + point(px(0.), px(4.))
}

/// A part of the panel below its own heading.
pub(crate) fn part(title: &'static str, beside: Option<AnyElement>, cx: &App) -> Div {
    let title = div()
        .id(title)
        .role(Role::Heading)
        .aria_label(title)
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.roles().text)
        .child(title)
        .test_support();
    let line = h_flex().h_6().gap_2().justify_between().child(title);
    v_flex().gap_1().child(line.children(beside))
}

/// The button below a list that isn't shown whole.
fn more(id: &'static str, label: impl Into<SharedString>) -> Button {
    Button::new(id).link().small().label(label)
}

/// A name after an icon or picture. The icons differ in size, and the texts start at one line.
fn with_icon(icon: impl IntoElement, text: impl Into<SharedString>) -> Div {
    h_flex()
        .min_w_0()
        .gap_2()
        .child(h_flex().w_6().flex_shrink_0().justify_center().child(icon))
        .child(name("value", text))
}

fn time_of(value: &Value) -> Option<DateTime<Utc>> {
    facts::time(value.as_str()?)
}

pub(crate) fn date_text(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%-d %b %Y").to_string()
}

pub(crate) fn day_text(date: NaiveDate) -> String {
    date.format("%-d %b %Y").to_string()
}

/// To the minute, in the time of this computer.
pub(crate) fn time_text(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    at.format("%-d %b %Y, %H:%M").to_string()
}

/// For a service goal. The clock can pass it before sync brings news.
pub(crate) fn due_text(until: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match until > now {
        true => format!("Due {}", time_text(until)),
        false => format!("Overdue since {}", time_text(until)),
    }
}

/// The same for a time as Jira writes it.
pub(crate) fn moment(value: &Value) -> Option<String> {
    time_of(value).map(time_text)
}

/// How long ago, or the date after a week.
pub(crate) fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - at).num_days() {
        ..7 => ago(at, now),
        _ => date_text(at),
    }
}

impl Panel {
    /// Someone who opened this from a plan would think that changes stay in it.
    fn outside_a_plan(&self, cx: &App) -> Option<AnyElement> {
        self.shell.upgrade()?.read(cx).screens.plan()?;
        let text = "You are outside the plan. Changes here go to Jira at once.";
        let line = div()
            .id("outside-a-plan")
            .role(Role::Note)
            .aria_label(text)
            .test_support()
            .px_4()
            .py_1p5()
            .text_sm()
            .bg(cx.roles().warning_tint)
            .child(text);
        Some(line.into_any_element())
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.edit_wanted(window, cx);
        self.carry(window, cx);
        self.prepare_writing(window, cx);
        if self.open.as_ref().is_some_and(|open| open.shows.is_some()) {
            let this = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.show_field(cx));
            });
        }
        self.fill_tables(window, cx);
        if let Some(opened) = self.opened.take() {
            window.on_next_frame(move |_, _| {
                println!("panel drawn after {} ms", opened.elapsed().as_millis());
            });
        }
        let roles = cx.roles();
        let label = match self.open.as_ref().map(|open| &open.key) {
            Some(key) if !key.is_empty() => format!("Work item {}", shown_key(key)),
            _ => "Work item".into(),
        };
        let body = self.open.as_ref().map(|open| match &open.content {
            Some(content) => self.body(open, content, window, cx),
            None => self.nothing(open.is_unread, cx).into_any_element(),
        });
        let scroll = self.open.as_ref().map(|open| open.scroll.clone());
        // Not a shadow, because the window cuts that off.
        // In a tab of its own there is nothing beside it that could have the keyboard.
        let shell = self.shell.upgrade();
        let is_alone = shell.is_some_and(|it| it.read(cx).screens.is_item());
        let has_ring =
            self.focus.is_focused(window) && window.last_input_was_keyboard() && !is_alone;
        let ring = has_ring.then(|| {
            let ring = div().absolute().inset_0().border_2();
            ring.border_color(roles.accent_text)
        });
        let drop_hint = self.drop_hint(window, cx);
        v_flex()
            .id("panel")
            .relative()
            .role(Role::Region)
            .aria_label(label)
            .test_support()
            .key_context(PANEL)
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(Self::files_move))
            .on_drop(cx.listener(Self::drop_files))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.scroll_with(&event.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .bg(roles.raised)
            .child(top::render(self, cx))
            .children(self.outside_a_plan(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(body)
                    .when_some(scroll, |body, scroll| body.vertical_scrollbar(&scroll)),
            )
            .children(top::lock_editor(self))
            .children(self.drawn_over(cx))
            .children(ring)
            .children(drop_hint)
    }
}

/// The Atlassian project of the nearest work item above this one that has one, with the key of
/// that. Jira's API doesn't give it to the ones below. Before it the keys of all that were looked at.
#[allow(clippy::type_complexity)]
fn project_above(
    store: &Store,
    site: &[Reference],
    item: &WorkItem,
) -> Result<(Vec<String>, Option<(String, Value)>), StoreError> {
    let is_it = |field: &&Reference| fields::is_atlassian_project(&field.json["schema"]);
    let mut seen = Vec::new();
    let Some(field) = site.iter().find(is_it) else {
        return Ok((seen, None));
    };
    let mut next = item.fields["parent"]["key"].as_str().map(String::from);
    while let Some(key) = next.take() {
        // Two that have each other as parent would go on forever.
        if key == item.key || seen.contains(&key) {
            break;
        }
        seen.push(key.clone());
        let Some(above) = store.work_item(&key)? else {
            break;
        };
        let project = &above.fields[&field.id];
        if !project.is_null() {
            return Ok((seen, Some((key, project.clone()))));
        }
        next = above.fields["parent"]["key"].as_str().map(String::from);
    }
    Ok((seen, None))
}
