//! Where someone starts in Confluence: "For you", "Recent", "Starred" and the drafts. All of them are
//! lists from the copy, so they are there at once and without a connection.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, Pixels, Point, Render, Role, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, MoveDown},
        live_region::LiveRegion,
        menu::{PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::{
    search::fold,
    store::StoreError,
    wiki::{
        Life, Store, Undo, WikiEvent,
        edits::NotNow,
        home::{Home, Item},
        links::link_to,
        macros::{NoResult, Reach},
    },
};

use super::{
    copy::WikiCopy,
    entries::{Line, by_day, fits, title_of},
    links::{How, Link, with_shell},
    page::Where,
    screens::WikiScreen,
    space,
};
use crate::{
    for_you::WIDEST,
    message::Notification,
    panel::rich_text::Beside,
    screens::{Screen, counted_tabs},
    shell::{LocalCopy, Shell, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{Note, notes_below, search_icon},
};

/// The setting with the name of the tab of "Recent" that was open last.
const TAB: &str = "app.confluence.recent";
/// How many rows a part of "For you" has before "Show all".
const FIRST: usize = 5;
/// While much changes, such as during the first copy, the lists are read at most this often.
const REST: Duration = Duration::from_secs(1);

/// The width of the tabs of "Recent".
const TABS: Pixels = px(330.);

/// More than any row has, also on a wallboard.
const HIGHEST: Pixels = px(80.);

const LAST: &str = "Pick up where you left off";
const NEWS: &str = "What happened";
const POPULAR: &str = "Popular this week";
/// The part of "Starred" with content.
pub const STARRED: &str = "Pages and other content";
/// The part with what isn't published, which is also a screen of its own.
pub const DRAFTS: &str = "Drafts";
const COPYING: &str = "Jirst is still copying Confluence.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Home,
    Recent,
    Starred,
    Drafts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Visited,
    WorkedOn,
    Owned,
    Drafts,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Visited, Tab::WorkedOn, Tab::Owned, Tab::Drafts];

    fn name(self) -> &'static str {
        match self {
            Tab::Visited => "Visited",
            Tab::WorkedOn => "Worked on",
            Tab::Owned => "Owned by me",
            Tab::Drafts => DRAFTS,
        }
    }

    /// What it says without any rows.
    fn nothing(self) -> (&'static str, &'static str) {
        match self {
            Tab::Visited => (
                "You haven't opened anything yet",
                "Pages and other content that you open in Jirst show up here.",
            ),
            Tab::WorkedOn => (
                "You haven't worked on anything yet",
                "What you make, change or comment on shows up here, also from the browser.",
            ),
            Tab::Owned => (
                "You don't own anything yet",
                "You own the pages that you make, until someone else becomes the owner.",
            ),
            Tab::Drafts => (
                "You have no drafts",
                "New pages and changes that you didn't publish show up here.",
            ),
        }
    }
}

pub struct HomePage {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    /// Has the settings.
    local: LocalCopy,
    /// The account.
    me: String,
    which: Which,
    tab: Tab,
    /// `None` until the copy was read.
    home: Option<Home>,
    /// There is no copy at all yet.
    has_no_copy: bool,
    trouble: Option<SharedString>,
    pub(super) lines: Vec<Line>,
    /// Rows that came while the pointer was on the ones on screen. They would move those.
    held: Option<Vec<Line>>,
    /// Something left the copy, so what is on the screen can't wait for the pointer.
    has_lost: bool,
    /// The parts that show all of their rows.
    pub(super) unfolded: Vec<&'static str>,
    search: Entity<InputState>,
    /// The row that the keyboard is on.
    cursor: Option<SharedString>,
    /// `cursor`, or the first row. For drawing.
    pub(super) here: Option<SharedString>,
    pub(super) has_ring: bool,
    /// Where the bottom of that row is, for its menu.
    pub(super) below: Rc<Cell<Point<Pixels>>>,
    /// Of the whole list, because the row itself isn't drawn when it is out of view.
    focus: FocusHandle,
    list: ListState,
    /// Someone came back, so the row they were on comes into view.
    comes_back: bool,
    /// Where the rows are.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    tabs_scroll: ScrollHandle,
    reading: Option<Task<()>>,
    /// The spaces and content whose star someone pressed since the list opened. Their rows stay, so
    /// another press gives the star back.
    pressed: HashSet<u64>,
    /// Stars that the copy doesn't have yet, each with the number of its press.
    unsaved: HashMap<u64, (bool, u64)>,
    presses: u64,
    /// These are in the copy since a read began, so the next read has them.
    saved: Vec<(u64, u64)>,
    /// The star that is being saved.
    saving: Option<Task<()>>,
    /// Something changed again while reading.
    reads_again: bool,
    /// What went while reading, which can still be in the answer.
    gone: Vec<u64>,
    _typing: Subscription,
}

impl Focusable for HomePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HomePage {
    pub fn new(
        which: Which,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<HomePage> {
        let (this, copy, local) = (
            cx.weak_entity(),
            shell.wiki.copy.clone(),
            shell.copy.clone(),
        );
        let me = shell.session().account.account_id.clone();
        let last = {
            let store = local.store.borrow();
            store.as_ref().and_then(|it| it.setting(TAB).ok().flatten())
        };
        let mut all = Tab::ALL.into_iter();
        let tab = all.find(|it| Some(it.name()) == last.as_deref());
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by title"));
            let typing = cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.list.scroll_to(ListOffset::default());
                    this.cursor = None;
                    this.arrange_now(cx);
                }
            });
            let mut page = HomePage {
                shell: this,
                copy,
                local,
                me,
                which,
                tab: match which {
                    Which::Drafts => Tab::Drafts,
                    _ => tab.unwrap_or(Tab::Visited),
                },
                home: None,
                has_no_copy: false,
                trouble: None,
                lines: Vec::new(),
                held: None,
                has_lost: false,
                unfolded: Vec::new(),
                search,
                cursor: None,
                here: None,
                has_ring: false,
                below: Rc::default(),
                focus: cx.focus_handle().tab_stop(true),
                list: ListState::new(0, ListAlignment::Top, px(400.)),
                comes_back: false,
                bounds: Rc::default(),
                tabs_scroll: ScrollHandle::new(),
                reading: None,
                pressed: HashSet::new(),
                unsaved: HashMap::new(),
                presses: 0,
                saved: Vec::new(),
                saving: None,
                reads_again: false,
                gone: Vec::new(),
                _typing: typing,
            };
            page.read(cx);
            page
        })
    }

    // Reading.

    /// It is on the screen again. Someone was elsewhere in the meantime, so rows may move.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.arrange_now(cx);
        self.has_lost = true;
        self.comes_back = true;
        self.read(cx);
    }

    /// This person changed what is on the screen, so the rows don't wait for the pointer.
    pub(super) fn read_now(&mut self, cx: &mut Context<Self>) {
        self.has_lost = true;
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        self.gone.clear();
        for (id, press) in self.saved.drain(..) {
            if self.unsaved.get(&id).is_some_and(|it| it.1 == press) {
                self.unsaved.remove(&id);
            }
        }
        let me = self.me.clone();
        let pressed = self.pressed.clone();
        let read = self
            .copy
            .read_soon(move |it| it.home(&me, &pressed, Utc::now()), cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let goes_on = this.update(cx, |this, cx| {
                this.take(read, cx);
                this.reads_again
            });
            if goes_on.unwrap_or(false) {
                cx.background_executor().timer(REST).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if std::mem::take(&mut this.reads_again) {
                    this.read(cx);
                }
            });
        }));
    }

    fn take(&mut self, read: Result<Option<Home>, StoreError>, cx: &mut Context<Self>) {
        self.trouble = None;
        self.has_no_copy = false;
        match read {
            Ok(Some(mut home)) => {
                home.forget(&self.gone);
                // What was in a space that left goes at once.
                let mut old = self.home.iter().flat_map(|it| &it.known);
                self.has_lost |= old.any(|id| !home.known.contains(id));
                for (id, (on, _)) in &self.unsaved {
                    home.set_star(*id, *on);
                }
                self.home = Some(home);
                // This answer can be from when more rows were kept.
                self.drop_unstarred();
            }
            Ok(None) => (self.home, self.has_no_copy) = (None, true),
            // What it says can be old, and what went could still be in it.
            Err(error) => {
                self.home = None;
                self.trouble = Some(error.to_string().into());
            }
        }
        // This answer can be from before someone came back. Then the next one is what counts.
        let (has_lost, comes_back) = (self.has_lost, self.comes_back);
        self.arrange(cx);
        self.has_lost = has_lost && self.reads_again;
        self.comes_back = comes_back && self.reads_again;
        if comes_back
            && self.cursor.is_some()
            && let Some(at) = self.at_cursor()
        {
            self.reveal(at);
        }
    }

    /// News from sync. What isn't on the screen reads itself again when it is.
    pub fn hear(&mut self, event: &WikiEvent, is_shown: bool, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Gone(ids) => {
                self.gone.extend(ids);
                self.has_lost = true;
                if let Some(home) = &mut self.home {
                    home.forget(ids);
                    self.arrange(cx);
                }
            }
            WikiEvent::Unreadable { .. } => self.has_lost = true,
            WikiEvent::Spaces
            | WikiEvent::Tree(_)
            | WikiEvent::Changed(_)
            | WikiEvent::Edits
            | WikiEvent::Made { .. }
            | WikiEvent::People
            | WikiEvent::Progress { .. }
            | WikiEvent::ExtrasComplete => {}
            _ => return,
        }
        if is_shown {
            self.read(cx);
        }
    }

    // The rows.

    fn words(&self, cx: &App) -> Vec<String> {
        let typed = fold(&self.search.read(cx).value());
        typed.split_whitespace().map(String::from).collect()
    }

    fn make_lines(&self, cx: &App) -> Vec<Line> {
        let Some(home) = &self.home else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        let words = self.words(cx);
        let fits = |it: &Item| fits(it, &words);
        match self.which {
            Which::Home => {
                let mut part = |name: &'static str, all: Vec<Line>, nothing: &'static str| {
                    let count = all.len();
                    lines.push(Line::Heading(name));
                    if count == 0 {
                        lines.push(Line::Said(name, nothing.into()));
                    }
                    let most = match self.unfolded.contains(&name) {
                        true => count,
                        false => FIRST,
                    };
                    lines.extend(all.into_iter().take(most));
                    if count > FIRST {
                        lines.push(Line::All(name, count));
                    }
                };
                let last = home.last.iter().map(|it| Line::mine(LAST, it));
                let nothing = match home.is_copied {
                    true => "Pages that you open, change or comment on show up here.",
                    false => COPYING,
                };
                part(LAST, last.collect(), nothing);
                let has_star = !(home.spaces.is_empty() && home.starred.is_empty());
                let nothing = match () {
                    () if !home.knows_extras || !home.knows_comments => COPYING,
                    () if !has_star => {
                        "Star or watch a space or a page, and what others do there shows up here."
                    }
                    () => "Nobody else changed what you starred or watch in the last 30 days.",
                };
                let news = home.news.iter().map(|it| Line::news(NEWS, it));
                part(NEWS, news.collect(), nothing);
                let nothing = match home.knows_extras && home.knows_comments {
                    true => "Pages that people comment on or like this week show up here.",
                    false => COPYING,
                };
                let popular = home.popular.iter().map(|it| Line::popular(POPULAR, it));
                part(POPULAR, popular.collect(), nothing);
            }
            Which::Recent | Which::Drafts => {
                let name = self.tab.name();
                let mine = match self.tab {
                    Tab::Visited => &home.opened,
                    Tab::WorkedOn => &home.worked,
                    Tab::Drafts => &home.drafts,
                    Tab::Owned => {
                        let owned = home.owned.iter().filter(|it| fits(&it.0));
                        let owned = owned.map(|(item, at)| (*at, Line::plain(name, item, *at)));
                        by_day(owned, Utc::now(), &mut lines);
                        return lines;
                    }
                };
                let mine = mine.iter().filter(|it| fits(&it.item));
                let mine = mine.map(|it| {
                    let line = match self.tab {
                        Tab::Drafts => Line::draft(name, it, home.drafted.get(&it.item.id)),
                        _ => Line::mine(name, it),
                    };
                    (Some(it.at), line)
                });
                by_day(mine, Utc::now(), &mut lines);
            }
            Which::Starred => {
                let has = |name: &str| words.iter().all(|it| fold(name).contains(it.as_str()));
                let spaces = home.spaces.iter().filter(|it| has(&it.name));
                let spaces: Vec<_> = spaces.map(|it| Line::Space(Rc::new(it.clone()))).collect();
                let content = home.starred.iter().filter(|it| fits(it));
                let content: Vec<_> = content.map(|it| Line::plain(STARRED, it, None)).collect();
                for (name, all) in [("Spaces", spaces), (STARRED, content)] {
                    if !all.is_empty() {
                        lines.push(Line::Heading(name));
                        lines.extend(all);
                    }
                }
            }
        }
        lines
    }

    /// A row whose star someone took away here goes now.
    fn forget_pressed(&mut self) {
        self.pressed.clear();
        self.drop_unstarred();
    }

    fn drop_unstarred(&mut self) {
        if let Some(home) = &mut self.home {
            let kept = &self.pressed;
            home.spaces
                .retain(|it| it.starred == Some(true) || kept.contains(&it.id));
            home.starred
                .retain(|it| it.starred || kept.contains(&it.id));
        }
    }

    /// What someone asked for doesn't wait for the pointer.
    fn arrange_now(&mut self, cx: &mut Context<Self>) {
        self.forget_pressed();
        self.has_lost = true;
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let lines = self.make_lines(cx);
        let ids = |lines: &[Line]| lines.iter().map(Line::id).collect::<Vec<_>>();
        let is_free = std::mem::take(&mut self.has_lost) || self.lines.is_empty();
        if lines == self.lines {
            self.held = None;
        } else if is_free || ids(&lines) == ids(&self.lines) {
            self.put(lines);
        } else {
            self.held = Some(lines);
        }
        cx.notify();
    }

    /// Shows these rows, with the one at the top in its place.
    fn put(&mut self, lines: Vec<Line>) {
        self.held = None;
        let top = self.list.logical_scroll_top();
        // Where the keyboard was, when its row goes.
        let was = self.at_cursor();
        let place = |id: &SharedString| lines.iter().position(|it| it.id() == *id);
        let kept = self.lines.get(top.item_ix..).unwrap_or_default().iter();
        let kept = kept.enumerate().find_map(|(after, line)| {
            // Of another row than the one at the top, only the start is known.
            let offset_in_item = match after {
                0 => top.offset_in_item,
                _ => px(0.),
            };
            Some(ListOffset {
                item_ix: place(&line.id())?,
                offset_in_item,
            })
        });
        self.lines = lines;
        self.list.reset(self.lines.len());
        let is_at_start = top.item_ix == 0 && top.offset_in_item == px(0.);
        if let Some(kept) = kept.filter(|_| !is_at_start) {
            self.list.scroll_to(kept);
        }
        let is_there = |id: &SharedString| self.lines.iter().any(|it| it.id() == *id);
        if self.cursor.as_ref().is_some_and(|id| !is_there(id)) {
            let next = self.lines.iter().skip(was.unwrap_or_default());
            let mut next = next.chain(self.lines.iter().rev());
            self.cursor = next.find(|it| it.can_open()).map(Line::id);
        }
    }

    fn show_held(&mut self) {
        if let Some(lines) = self.held.take() {
            self.put(lines);
        }
    }

    fn at_cursor(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref();
        let at = cursor.and_then(|id| self.lines.iter().position(|it| it.id() == *id));
        at.or_else(|| self.lines.iter().position(Line::can_open))
    }

    // What someone does.

    fn open_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if let Some(store) = self.local.store.borrow_mut().as_mut() {
            // Without it, only the next start is different.
            let _ = store.set_setting(TAB, tab.name());
        }
        self.cursor = None;
        self.lines.clear();
        self.list.reset(0);
        self.arrange_now(cx);
    }

    fn unfold(&mut self, part: &'static str, cx: &mut Context<Self>) {
        let opens = !self.unfolded.contains(&part);
        match opens {
            true => self.unfolded.push(part),
            false => self.unfolded.retain(|it| *it != part),
        }
        self.arrange_now(cx);
        // The first new row takes the place of the button.
        let place = |line: Line| self.lines.iter().position(|it| it.id() == line.id());
        let to = match opens {
            true => place(Line::Heading(part)).map(|at| at + 1 + FIRST),
            false => place(Line::All(part, 0)),
        };
        if let Some(to) = to.filter(|at| *at < self.lines.len()) {
            self.cursor = Some(self.lines[to].id());
            self.list.scroll_to_reveal_item(to);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let Some(here) = self.at_cursor() else { return };
        // On a star these press that button.
        let is_on_row = self.focus.is_focused(window);
        let is_plain = !(held.control || held.alt || held.platform);
        let opens = is_on_row && (key == "enter" || key == "space" && is_plain);
        let has_menu = is_on_row && (key == "menu" || key == "f10" && held.shift);
        if is_on_row
            && key == "delete"
            && is_plain
            && let Line::Content {
                part: DRAFTS, item, ..
            } = &self.lines[here]
        {
            cx.stop_propagation();
            let id = item.id;
            let delete = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.delete_any_draft(id, window, cx);
            };
            return with_shell(&self.shell, delete, window, cx);
        }
        if opens || has_menu {
            cx.stop_propagation();
            let line = self.lines[here].clone();
            return match opens {
                true => self.open(&line, How::of(held, cx), window, cx),
                false => self.open_menu(&line, self.below.get(), window, cx),
            };
        }
        if !is_plain || held.shift {
            return;
        }
        let mut places = (0..self.lines.len()).filter(|at| self.lines[*at].can_open());
        let to = match key {
            "up" => places.rfind(|at| *at < here),
            "down" => places.find(|at| *at > here),
            "home" => places.next(),
            "end" => places.next_back(),
            _ => return,
        };
        cx.stop_propagation();
        self.go_to(to.unwrap_or(here), window, cx);
    }

    fn reveal(&self, to: usize) {
        // With the first row its heading comes into view too.
        let is_first = !self.lines[..to].iter().any(Line::can_open);
        let to = if is_first { 0 } else { to };
        let is_below = to > self.list.logical_scroll_top().item_ix;
        // A row that was never drawn has no height, and then the list stops too early.
        if is_below && self.list.bounds_for_item(to).is_none() {
            // All of them are new when others came or went. These are in view anyway.
            let first = self.list.logical_scroll_top().item_ix;
            let in_view = self.list.viewport_bounds().size.height / HIGHEST;
            if ((to - first + 1) as f32) < in_view {
                return;
            }
            self.list.scroll_to(ListOffset {
                item_ix: to,
                offset_in_item: px(0.),
            });
        } else {
            self.list.scroll_to_reveal_item(to);
        }
    }

    fn go_to(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(self.lines[to].id());
        self.reveal(to);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn open(
        &mut self,
        line: &Line,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some(line.id());
        cx.notify();
        match line {
            Line::Heading(_) | Line::Said(..) => {}
            Line::All(part, _) => self.unfold(part, cx),
            Line::Space(space) => {
                let space = space.id.to_string();
                let to = Screen::Wiki(WikiScreen::Space { space });
                let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.go(to, window, cx);
                };
                with_shell(&self.shell, go, window, cx);
            }
            Line::Content { item, .. } => {
                let id = item.id;
                let open =
                    move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                        shell.open_content(id, None, how, Where::Main, window, cx);
                    };
                with_shell(&self.shell, open, window, cx);
            }
        }
    }

    pub(super) fn open_menu(
        &mut self,
        line: &Line,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(line, Line::Content { .. } | Line::Space(_)) {
            return;
        }
        self.cursor = Some(line.id());
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        cx.notify();
        let id = match line {
            Line::Content {
                part: DRAFTS, item, ..
            } => return self.draft_menu(item, at, window, cx),
            Line::Content { item, .. } => item.id,
            Line::Space(space) => {
                let key = space.key.clone();
                let open =
                    move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                        if let Some(url) = space::address(&shell.session().credentials.site, &key) {
                            let link = Link::new(url.into(), false);
                            shell.link_beside(link, Beside::Menu(at), window, cx);
                        }
                    };
                return with_shell(&self.shell, open, window, cx);
            }
            _ => return,
        };
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.content_menu(id, at, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    /// What someone can do with a draft, wherever it is from.
    fn draft_menu(
        &self,
        item: &Item,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        type Act = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);
        let id = item.id;
        let delete = match item.status {
            Life::Draft => "Delete draft",
            _ => "Discard changes",
        };
        let all: [(&str, IconName, Option<Act>); 4] = [
            (
                "Open",
                IconName::Pencil,
                // One whose page is gone has nothing to edit it on.
                (!item.is_gone).then_some(|shell, id, window, cx| {
                    shell.edit_content(id, window, cx);
                }),
            ),
            (
                "Open in side panel",
                IconName::PanelRight,
                (!item.is_gone).then_some(|shell, id, window, cx| {
                    shell.open_content(id, None, How::Side, Where::Main, window, cx);
                }),
            ),
            (
                match item.live && item.status == Life::Draft {
                    true => "Create live doc",
                    false => "Publish…",
                },
                IconName::Upload,
                (!item.is_gone).then_some(Shell::publish_content),
            ),
            (delete, IconName::Trash, Some(Shell::delete_any_draft)),
        ];
        let label = format!("Actions for {}", title_of(item));
        let shell = self.shell.clone();
        let open = move |this: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let menu = PopupMenu::build(window, cx, move |menu, _, _| {
                let menu = menu.accessibility_label(label).min_w(px(180.));
                let all = all
                    .into_iter()
                    .filter_map(|(name, icon, act)| Some((name, icon, act?)));
                all.fold(menu, |menu, (name, icon, act)| {
                    let shell = shell.clone();
                    let item = PopupMenuItem::new(name).icon(icon);
                    menu.item(item.on_click(move |_, window, cx| {
                        let act = move |shell: &mut Shell,
                                        window: &mut Window,
                                        cx: &mut Context<Shell>| {
                            act(shell, id, window, cx);
                        };
                        with_shell(&shell, act, window, cx);
                    }))
                })
            });
            this.open_menu_at(at, menu, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    pub(super) fn star_content(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        self.press(format!("{STARRED}-{id}").into(), id, on);
        self.save(id, false, move |store| store.star(id, on, Utc::now()), cx);
    }

    pub(super) fn star_space(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        self.press(format!("space-{id}").into(), id, on);
        self.save(
            id,
            true,
            move |store| store.star_space(id, on, Utc::now()),
            cx,
        );
    }

    fn press(&mut self, row: SharedString, id: u64, on: bool) {
        if let Some(line) = self.lines.iter_mut().find(|it| it.id() == row) {
            line.set_star(on);
        }
        if let Some(home) = &mut self.home {
            home.set_star(id, on);
        }
        self.presses += 1;
        self.pressed.insert(id);
        self.unsaved.insert(id, (on, self.presses));
        self.cursor = Some(row);
    }

    /// Puts a star in the queue.
    fn save(
        &mut self,
        id: u64,
        is_space: bool,
        act: impl FnOnce(&mut Store) -> Result<Result<Undo, NotNow>, StoreError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let mut away = self.copy.away();
        // One after the other, so the last press counts.
        let (before, press) = (self.saving.take(), self.presses);
        let saving = cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            match away.with(act) {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(why)) => Err(why.to_string()),
                Err(NoResult::Closed) => Err("Jirst has no copy of Confluence now".into()),
                Err(why) => Err(why.to_string()),
            }
        });
        self.saving = Some(cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let _ = this.update(cx, |this, cx| {
                let shell = this.shell.clone();
                let has_failed = saved.is_err();
                if this.unsaved.get(&id).is_some_and(|it| it.1 == press) {
                    match this.reading.is_some() && !has_failed {
                        // What is being read now can still have the old star.
                        true => this.saved.push((id, press)),
                        false => drop(this.unsaved.remove(&id)),
                    }
                }
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| match saved {
                        Ok(()) => {
                            shell.send_wiki_edits(cx);
                            if is_space {
                                // It has the star of the open space.
                                shell.tell_tree(&WikiEvent::Spaces, cx);
                            }
                        }
                        Err(why) => {
                            let said = Notification::error(why).title("The star didn't change");
                            shell.notify(said.stays(), cx);
                        }
                    });
                });
                match has_failed {
                    // It shows what the copy has.
                    true => this.show(cx),
                    false => this.read(cx),
                }
            });
        }));
        cx.notify();
    }

    // How it looks.

    fn is_filtered(&self, cx: &App) -> bool {
        self.which != Which::Home && !self.words(cx).is_empty()
    }

    /// Whether the list can miss something, because sync isn't there yet.
    fn is_partial(&self) -> bool {
        let Some(home) = &self.home else { return false };
        match (self.which, self.tab) {
            (Which::Drafts, _) | (Which::Recent, Tab::Drafts | Tab::Visited) => false,
            (Which::Recent, Tab::Owned) => !home.is_copied,
            (Which::Starred, _) => !home.is_copied || !home.knows_extras,
            (Which::Home, _) | (Which::Recent, Tab::WorkedOn) => {
                !(home.is_copied && home.knows_extras && home.knows_comments)
            }
        }
    }

    /// Instead of the rows. `None` until the copy was read.
    fn nothing(&self, cx: &App) -> Option<(SharedString, SharedString)> {
        if let Some(why) = &self.trouble {
            return Some((
                "Jirst can't read its copy of Confluence".into(),
                why.clone(),
            ));
        }
        if self.has_no_copy {
            let text = "Your pages show up here when Jirst has copied them.";
            return Some(("Nothing here yet".into(), text.into()));
        }
        self.home.as_ref()?;
        let (title, text) = match self.which {
            _ if self.is_filtered(cx) => ("Nothing found", "No title here has these words."),
            _ if self.is_partial() => ("Still copying", "More can come."),
            Which::Starred => (
                "Nothing has a star yet",
                "Star a space or a page to find it here.",
            ),
            _ => self.tab.nothing(),
        };
        Some((title.into(), text.into()))
    }

    /// For a screen reader: what the filter found.
    fn heard(&self, cx: &App) -> SharedString {
        if !self.is_filtered(cx) {
            return SharedString::default();
        }
        match self.lines.iter().filter(|it| it.can_open()).count() {
            0 => "Nothing found".into(),
            count => format!("{} found", thousands(count as u64)).into(),
        }
    }

    fn filter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let input = Input::new(&self.search)
            .id("filter-by-title")
            .aria_label("Filter by title")
            .small()
            .cleanable(true)
            .prefix(search_icon(cx));
        div()
            .w(px(240.))
            .min_w(px(120.))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                if let Some(first) = this.lines.iter().position(Line::can_open) {
                    this.go_to(first, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if !this.search.read(cx).value().is_empty() {
                    cx.stop_propagation();
                    this.search
                        .update(cx, |it, cx| it.set_value("", window, cx));
                    // That sends no news of its own.
                    this.arrange_now(cx);
                }
            }))
            .child(input)
    }

    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let drafts = self.home.as_ref().map_or(0, |it| it.drafts.len());
        let tabs = Tab::ALL.map(|tab| {
            let count = (tab == Tab::Drafts && drafts > 0).then_some(drafts);
            (tab.name(), count)
        });
        let page = cx.weak_entity();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.open_tab(Tab::ALL[at], cx));
        };
        let on = Tab::ALL.iter().position(|it| *it == self.tab);
        counted_tabs(
            "Recent",
            tabs.into_iter(),
            on,
            open,
            &self.tabs_scroll,
            cx.roles().page,
            cx,
        )
    }

    fn notes(&self) -> Vec<Note> {
        let note = |text: &'static str, detail: &'static str| Note {
            text: text.into(),
            detail: detail.into(),
            is_problem: false,
            button: None,
        };
        if self.is_partial() && !self.lines.is_empty() {
            return vec![note("Still copying. More can come.", "")];
        }
        if (self.which, self.tab) == (Which::Recent, Tab::Visited) {
            return vec![note(
                "Only what you opened in Jirst",
                "Confluence doesn't tell other apps what you opened in the browser.",
            )];
        }
        Vec::new()
    }
}

impl Render for HomePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_under_pointer =
            window.is_window_active() && self.bounds.get().contains(&window.mouse_position());
        if !is_under_pointer {
            self.show_held();
        }
        self.has_ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        self.here = self.at_cursor().map(|at| self.lines[at].id());
        let label = match self.which {
            Which::Home => "For you",
            Which::Recent | Which::Drafts => self.tab.name(),
            Which::Starred => "Starred",
        };
        let bounds = self.bounds.clone();
        let body = match self.lines.is_empty() {
            true => {
                bounds.take();
                let nothing = self.nothing(cx);
                let has_failed = self.trouble.is_some();
                let nothing = nothing.map(|(title, text)| {
                    let header = EmptyHeader::new()
                        .title(EmptyTitle::new().child(title.clone()))
                        .description(EmptyDescription::new().child(text));
                    let again = Button::new("read-again")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, window, cx| {
                            // The button goes.
                            this.focus.focus(window, cx);
                            this.read(cx);
                        }));
                    let empty = Empty::new().header(header).when(has_failed, |empty| {
                        empty.content(EmptyContent::new().child(again))
                    });
                    div()
                        .id("nothing")
                        .role(Role::Status)
                        .aria_label(title)
                        .size_full()
                        .child(empty)
                        .test_support()
                });
                // The keyboard can be here already when the first rows come.
                let place = div().size_full().track_focus(&self.focus);
                place.children(nothing).into_any_element()
            }
            false => {
                let rows = list(
                    self.list.clone(),
                    cx.processor(|this, at: usize, _, cx| this.draw_line(at, cx)),
                );
                div()
                    .id("wiki-rows")
                    .role(Role::List)
                    .aria_label(label)
                    .key_context(LIST)
                    .test_support()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    // What was held back can come once the pointer is gone.
                    .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_prepaint(move |place, _, _| bounds.set(place))
                    .size_full()
                    .child(rows.size_full())
                    .vertical_scrollbar(&self.list)
                    .into_any_element()
            }
        };
        let news = self.held.is_some().then(|| {
            let show = Button::new("show-new")
                .link()
                .small()
                .label("Show what changed")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_held();
                    // The button goes.
                    this.focus.focus(window, cx);
                    cx.notify();
                }));
            let news = div().id("news").role(Role::Status);
            news.aria_label("The list changed").child(show)
        });
        let heard = LiveRegion::new("home-heard", self.heard(cx));
        let head = (self.which != Which::Home).then(|| {
            let tabs = (self.which == Which::Recent).then(|| self.tabs(cx));
            h_flex()
                .flex_shrink_0()
                .w_full()
                .max_w(WIDEST)
                .px_4()
                .pb_2()
                .gap_x_3()
                .gap_y_1()
                .justify_between()
                // The filter goes below the tabs when there is no room for all of them.
                .flex_wrap()
                .children(tabs.map(|it| {
                    // The names line up with the title.
                    let tabs = div().min_w_0().flex_1().flex_basis(TABS).ml_neg_4();
                    tabs.child(it)
                }))
                .child(self.filter(cx))
        });
        v_flex()
            .id("wiki-home")
            .relative()
            .size_full()
            .child(div().absolute().size_0().overflow_hidden().child(heard))
            .children(head)
            .child(div().flex_1().min_h_0().child(body))
            // Over the rows, so nothing moves when it comes.
            .children(news.map(|it| {
                div()
                    .absolute()
                    .bottom_2()
                    .right_4()
                    .px_2()
                    .rounded_md()
                    .bg(cx.roles().raised)
                    .shadow(crate::theme::raised_shadow(cx))
                    .child(it)
            }))
            .children(notes_below(self.notes(), cx))
    }
}

impl Shell {
    pub(crate) fn tell_home(&self, event: &WikiEvent, cx: &mut Context<Self>) {
        let open = self.home_page();
        for page in self.screens.all::<HomePage>() {
            let is_shown = open.as_ref() == Some(&page);
            page.update(cx, |page, cx| page.hear(event, is_shown, cx));
        }
    }

    /// The start screen of Confluence that is open.
    pub(crate) fn home_page(&self) -> Option<Entity<HomePage>> {
        self.screens.view()?.downcast().ok()
    }
}

impl Shell {
    /// What can be done with a link to this content.
    pub(crate) fn content_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let site = &self.session().credentials.site;
        let url = self.wiki.copy.read(|store| {
            let Some(content) = store.content(id)? else {
                return Ok(None);
            };
            let space = store.space(content.space)?;
            Ok(space.and_then(|it| link_to(site, &it.key, &content, None, None)))
        });
        match url.ok().flatten().flatten() {
            Some(url) => {
                let link = Link::new(String::from(url).into(), false);
                self.link_beside(link, Beside::Menu(at), window, cx);
            }
            None => self.inform("Confluence has no link to this".into(), cx),
        }
    }
}
