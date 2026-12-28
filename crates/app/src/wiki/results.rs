//! What a search in Confluence found, as a list: first what the copy has, and below that what only
//! Confluence knows. The page "Search" and the labels both show it.

use std::{cell::Cell, collections::HashSet, ops::Range, rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    HighlightStyle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    Role, ScrollStrategy, SharedString, StyledText, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        live_region::LiveRegion,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::wiki::{
    Asked,
    calls::search::Rows,
    cql::{CqlError, Hit, What},
    find::{self, Marked, Of, Search},
};

use super::{
    finder::{Finder, FinderEvent},
    labels::Labels,
    links::{How, Link, LinkMenu, OpenAtSide, OpenInTab, look_of, with_shell},
    page::{Goal, Where},
    screens::WikiScreen,
    search::SearchPage,
    tree::letters,
};
use crate::{
    panel::{date_text, rich_text::Beside},
    screens::Screen,
    shell::{Shell, ShellEvent, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{LONG_NAME, Note, name, section, stay_in_view},
    window_tabs::{InTab, opens::*},
};

/// How many come at a time.
const MANY: usize = 50;
/// After the last change, before Confluence is asked. The copy answers at once.
const REST: Duration = Duration::from_millis(500);
/// How often it asks on by itself, when Confluence gives only what is here already.
const MOST_EMPTY: usize = 4;

/// The height of a result without a piece of its text. Each line of that adds one of these.
const SHORT: Pixels = px(58.);
const TEXT_LINE: Pixels = px(20.);
/// What stands next to the text of a result.
const BESIDE: Pixels = px(60.);
const LINE: Pixels = px(40.);

enum Remote {
    /// The copy knows everything.
    Not,
    Asking,
    Here {
        rows: Vec<Rc<find::Row>>,
        next: Option<String>,
        is_asking: bool,
        /// Why the next ones didn't come.
        why: Option<Asked>,
    },
    Failed(Asked),
}

#[derive(Clone)]
enum Entry {
    Hit(Rc<find::Row>),
    /// Above what comes from Confluence.
    Head,
    /// Why there is nothing below that, and whether someone can do something about it.
    Said {
        has_button: bool,
    },
    /// The next ones, from Confluence or from here.
    More {
        of_confluence: bool,
    },
}

impl Entry {
    fn can_open(&self) -> bool {
        matches!(
            self,
            Entry::Hit(_) | Entry::More { .. } | Entry::Said { has_button: true }
        )
    }

    fn height(&self, width: Pixels) -> Pixels {
        match self {
            Entry::Hit(row) => SHORT + TEXT_LINE * lines_of(row, width),
            _ => LINE,
        }
    }
}

/// How many lines the piece of text gets in a list this wide.
///
/// ponytail: a guess from the number of letters, because shaping every row of a long list costs more. When
/// it is wrong, a line ends in "…" or stays empty.
fn lines_of(row: &find::Row, width: Pixels) -> usize {
    const LETTER: Pixels = px(6.6);
    match &row.piece {
        None => 0,
        Some(it) if LETTER * it.text.chars().count() <= width - BESIDE => 1,
        Some(_) => 2,
    }
}

struct Answer {
    hits: Vec<Hit>,
    rows: Vec<find::Row>,
    asks: bool,
    without_text: usize,
}

pub struct Results {
    shell: WeakEntity<Shell>,
    pub finder: Entity<Finder>,
    search: Option<Search>,
    /// Everything that the copy found, in order.
    hits: Vec<Hit>,
    /// The first of those.
    rows: Vec<Rc<find::Row>>,
    /// How many of them someone wants to see.
    wanted: usize,
    /// The answer isn't about this search yet, so nothing of the list has to stay.
    is_new: bool,
    has_answer: bool,
    /// Why the copy can't answer.
    pub error: Option<CqlError>,
    without_text: usize,
    remote: Remote,
    /// What went while Confluence was asked, which can still be in its answer.
    gone: Vec<u64>,
    /// The copy couldn't be read.
    has_failed: bool,
    empty: usize,
    entries: Vec<Entry>,
    cursor: usize,
    /// The row with the cursor.
    focus: FocusHandle,
    /// Someone went from here to a result, so the keyboard comes back to it.
    is_left: Cell<bool>,
    /// Where the bottom of that row is, for its menu.
    below: Rc<Cell<Point<Pixels>>>,
    scroll: VirtualListScrollHandle,
    width: Rc<Cell<Pixels>>,
    searching: Option<Task<()>>,
    asking: Option<Task<()>>,
    _following: Subscription,
}

/// The search on the screen has another answer.
pub struct Answered;

impl EventEmitter<Answered> for Results {}

/// What was there stays in its place, and what is new comes below it.
fn in_order(old: &[Hit], new: Vec<Hit>) -> Vec<Hit> {
    if old.is_empty() {
        return new;
    }
    let still: HashSet<Hit> = new.iter().copied().collect();
    let was: HashSet<Hit> = old.iter().copied().collect();
    let kept = old.iter().copied().filter(|it| still.contains(it));
    let added = new.into_iter().filter(|it| !was.contains(it));
    kept.chain(added).collect()
}

/// Whether it is one of these, or on one of them.
fn is_of(of: &Of, ids: &[u64]) -> bool {
    match of {
        Of::Content { id, .. } => ids.contains(id),
        Of::File { page, .. } => page.is_some_and(|it| ids.contains(&it)),
        Of::Comment { page, .. } => page.is_some_and(|it| ids.contains(&it)),
        Of::Space { .. } => false,
    }
}

impl Results {
    pub fn new(shell: &Shell, cx: &mut Context<Shell>) -> Entity<Results> {
        let (weak, finder) = (cx.weak_entity(), shell.wiki.finder.clone());
        finder.update(cx, |finder, cx| finder.start(cx));
        cx.new(|cx| {
            let following = cx.subscribe(&finder, |this: &mut Results, _, event, cx| {
                match event {
                    FinderEvent::Gone(ids) => this.forget(ids, cx),
                    FinderEvent::Left(keys) => {
                        if let Remote::Here { rows, .. } = &mut this.remote {
                            rows.retain(
                                |it| !matches!(&it.of, Of::Space { key } if keys.contains(key)),
                            );
                        }
                    }
                    FinderEvent::New => {}
                }
                this.run(cx);
            });
            Results {
                shell: weak,
                finder,
                search: None,
                hits: Vec::new(),
                rows: Vec::new(),
                wanted: MANY,
                is_new: false,
                has_answer: false,
                error: None,
                without_text: 0,
                remote: Remote::Not,
                gone: Vec::new(),
                has_failed: false,
                empty: 0,
                entries: Vec::new(),
                cursor: 0,
                focus: cx.focus_handle().tab_stop(true),
                is_left: Cell::new(false),
                below: Rc::default(),
                scroll: VirtualListScrollHandle::new(),
                width: Rc::default(),
                searching: None,
                asking: None,
                _following: following,
            }
        })
    }

    /// Looks for something else. The old results stay until the new ones are there.
    pub fn look_for(&mut self, search: Search, cx: &mut Context<Self>) {
        if self.search.as_ref() == Some(&search) {
            return;
        }
        self.is_new = true;
        (self.wanted, self.empty) = (MANY, 0);
        self.asking = None;
        if search.is_empty() {
            self.search = None;
            self.searching = None;
            self.clear(cx);
            return;
        }
        self.search = Some(search);
        self.run(cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        (self.hits, self.rows) = (Vec::new(), Vec::new());
        (self.has_answer, self.error, self.without_text) = (false, None, 0);
        self.has_failed = false;
        self.remote = Remote::Not;
        self.asking = None;
        self.arrange(cx);
    }

    /// Asks the copy. A later question takes the place of this one, so an older answer never comes
    /// after a newer one.
    fn run(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.search.clone() else {
            return cx.notify();
        };
        let finder = self.finder.read(cx);
        let Some(known) = finder.known().cloned() else {
            // It says when it has read something. Without a copy nothing stays on the screen.
            self.searching = None;
            if !finder.is_reading() {
                self.is_new = true;
                self.clear(cx);
            }
            return cx.notify();
        };
        let (now, site, wanted) = (finder.now(), finder.site.clone(), self.wanted);
        let old = match self.is_new {
            true => Vec::new(),
            false => self.hits.clone(),
        };
        let read = finder.copy.read_soon(
            move |store| {
                let found = match find::advanced(store, &known, &search, &now)? {
                    Ok(found) => found,
                    Err(error) => return Ok(Err(error)),
                };
                let hits = in_order(&old, found.hits);
                let first = &hits[..wanted.min(hits.len())];
                let rows = find::rows(store, &known, &search, first, &site)?;
                Ok(Ok(Answer {
                    rows,
                    hits,
                    asks: found.asks,
                    without_text: found.without_text,
                }))
            },
            cx,
        );
        self.searching = Some(cx.spawn(async move |this, cx| {
            let answer = read.await.ok().flatten();
            let _ = this.update(cx, |this, cx| this.take(answer, cx));
        }));
        cx.notify();
    }

    fn take(&mut self, answer: Option<Result<Answer, CqlError>>, cx: &mut Context<Self>) {
        self.searching = None;
        let answer = match answer {
            Some(Ok(answer)) => answer,
            Some(Err(error)) if matches!(self.search, Some(Search::Filters(_))) => {
                // Such as a word that starts with a star. What was found before is about other words.
                self.is_new = true;
                self.clear(cx);
                self.error = Some(error);
                return cx.emit(Answered);
            }
            Some(Err(error)) => {
                // What was found before stays while someone is still writing, but nobody asks
                // Confluence for more of it.
                self.error = Some(error);
                match &mut self.remote {
                    // "Nothing else" isn't sure, because nobody looks any further.
                    Remote::Here { rows, .. } if rows.is_empty() => self.remote = Remote::Not,
                    Remote::Here {
                        next, is_asking, ..
                    } => (*next, *is_asking) = (None, false),
                    Remote::Asking => self.remote = Remote::Not,
                    Remote::Not | Remote::Failed(_) => {}
                }
                self.arrange(cx);
                return cx.emit(Answered);
            }
            None => {
                self.is_new = true;
                self.clear(cx);
                self.has_failed = true;
                return cx.emit(Answered);
            }
        };
        let was_new = std::mem::take(&mut self.is_new);
        (self.has_answer, self.error, self.has_failed) = (true, None, false);
        self.hits = answer.hits;
        self.rows = answer.rows.into_iter().map(Rc::new).collect();
        self.without_text = answer.without_text;
        if was_new {
            self.remote = Remote::Not;
            self.cursor = 0;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        if answer.asks && matches!(self.remote, Remote::Not) {
            self.remote = Remote::Asking;
            self.ask(None, REST, cx);
        }
        self.arrange(cx);
        cx.emit(Answered);
    }

    // What Confluence adds.

    fn ask(&mut self, next: Option<String>, after: Duration, cx: &mut Context<Self>) {
        let Some(search) = self.search.clone() else {
            return;
        };
        self.gone.clear();
        self.asking = Some(cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            let asking = this.update(cx, |this, cx| {
                this.finder.read_with(cx, |it, cx| it.ask(search, next, cx))
            });
            let Ok(asking) = asking else { return };
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| this.hear(answer, cx));
        }));
    }

    fn hear(&mut self, answer: Result<Rows, Asked>, cx: &mut Context<Self>) {
        self.asking = None;
        let answer = match (answer, &mut self.remote) {
            (Ok(answer), _) => answer,
            // "Show more" is there again.
            (Err(error), Remote::Here { is_asking, why, .. }) => {
                (*is_asking, *why) = (false, Some(error));
                return cx.notify();
            }
            (Err(why), _) => {
                self.remote = Remote::Failed(why);
                return self.arrange(cx);
            }
        };
        let mut rows = match &mut self.remote {
            Remote::Here { rows, .. } => std::mem::take(rows),
            _ => Vec::new(),
        };
        let had = rows.len();
        for row in answer.rows {
            if is_of(&row.of, &self.gone) {
                continue;
            }
            let is_here = self.is_here(&row.of, cx) || rows.iter().any(|it| it.of == row.of);
            if !is_here {
                rows.push(Rc::new(row));
            }
        }
        let goes_on = answer.next.is_some() && rows.len() == had && self.empty < MOST_EMPTY;
        if goes_on {
            self.empty += 1;
            self.ask(answer.next.clone(), Duration::ZERO, cx);
        }
        self.remote = Remote::Here {
            rows,
            next: answer.next,
            is_asking: goes_on,
            why: None,
        };
        self.arrange(cx);
    }

    /// Whether the copy found it too.
    fn is_here(&self, of: &Of, cx: &App) -> bool {
        let has = |fits: &dyn Fn(&Hit) -> bool| self.hits.iter().any(fits);
        match of {
            Of::Content { id, .. } => has(&|it| {
                it.id == *id && !matches!(it.what, What::File | What::Comment | What::Space)
            }),
            Of::File { id, .. } => {
                has(&|it| it.what == What::File && format!("att{}", it.id) == *id)
            }
            Of::Comment { .. } => false,
            Of::Space { key } => {
                let known = self.finder.read(cx).known();
                let id = known.and_then(|it| it.space_with_key(key)).map(|it| it.id);
                has(&|it| it.what == What::Space && Some(it.id) == id)
            }
        }
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.remote = Remote::Asking;
        self.ask(None, Duration::ZERO, cx);
        self.arrange(cx);
    }

    fn show_more(&mut self, of_confluence: bool, cx: &mut Context<Self>) {
        if !of_confluence {
            self.wanted += MANY;
            return self.run(cx);
        }
        let Remote::Here {
            next,
            is_asking,
            why,
            ..
        } = &mut self.remote
        else {
            return;
        };
        if *is_asking || next.is_none() {
            return;
        }
        (*is_asking, *why) = (true, None);
        self.empty = 0;
        let next = next.clone();
        self.ask(next, Duration::ZERO, cx);
        cx.notify();
    }

    // The list.

    /// These are gone, or this person may not see them any more.
    fn forget(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        if self.asking.is_some() {
            self.gone.extend(ids);
        }
        self.rows.retain(|it| !is_of(&it.of, ids));
        let is_content = |it: &Hit| !matches!(it.what, What::File | What::Comment | What::Space);
        self.hits
            .retain(|it| !(is_content(it) && ids.contains(&it.id)));
        if let Remote::Here { rows, .. } = &mut self.remote {
            rows.retain(|it| !is_of(&it.of, ids));
        }
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let on = match self.entries.get(self.cursor) {
            Some(Entry::Hit(row)) => Some(row.of.clone()),
            _ => None,
        };
        let mut all: Vec<Entry> = self.rows.iter().cloned().map(Entry::Hit).collect();
        if self.hits.len() > self.wanted {
            all.push(Entry::More {
                of_confluence: false,
            });
        }
        match &self.remote {
            Remote::Not => {}
            Remote::Asking => all.extend([Entry::Head, Entry::Said { has_button: false }]),
            Remote::Failed(why) => {
                let has_button = !is_refusal(why);
                all.extend([Entry::Head, Entry::Said { has_button }]);
            }
            Remote::Here { rows, next, .. } => {
                // The copy can have found one of them since.
                let rows = rows.iter().filter(|it| !self.is_here(&it.of, cx));
                let rows: Vec<Entry> = rows.cloned().map(Entry::Hit).collect();
                all.push(Entry::Head);
                if rows.is_empty() && next.is_none() {
                    all.push(Entry::Said { has_button: false });
                }
                all.extend(rows);
                if next.is_some() {
                    all.push(Entry::More {
                        of_confluence: true,
                    });
                }
            }
        }
        self.entries = all;
        let same = self
            .entries
            .iter()
            .position(|it| matches!(it, Entry::Hit(row) if Some(&row.of) == on.as_ref()));
        self.cursor = same.unwrap_or(self.cursor);
        self.fix_cursor();
        cx.notify();
    }

    /// Puts it on something that opens, the nearest one below or else above.
    fn fix_cursor(&mut self) {
        let mut places = (0..self.entries.len()).filter(|at| self.entries[*at].can_open());
        let last = places.clone().next_back();
        let next = places.find(|at| *at >= self.cursor);
        self.cursor = next.or(last).unwrap_or_default();
    }

    fn has_hits(&self) -> bool {
        let mut all = self.entries.iter();
        all.any(|it| matches!(it, Entry::Hit(_)))
    }

    /// The keyboard goes to the first result.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_hits() {
            return false;
        }
        self.cursor = 0;
        self.fix_cursor();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Where the keyboard was when someone opened a result.
    pub fn come_back(&self) -> Option<FocusHandle> {
        let was_here = self.is_left.replace(false) && self.has_hits();
        was_here.then(|| self.focus.clone())
    }

    /// Such as "12 results, 3 more in Confluence", because those can be far below. `None` while there
    /// is no answer.
    pub fn count(&self) -> Option<SharedString> {
        if !self.has_answer {
            return None;
        }
        let here = match self.hits.len() {
            0 if !self.has_hits() => return None,
            0 => "Nothing on this computer".into(),
            1 => "1 result".into(),
            count => format!("{} results", thousands(count as u64)),
        };
        let there = match &self.remote {
            Remote::Here { next, .. } => {
                // Without what the copy found since.
                let hits = self.entries.iter();
                let hits = hits.filter(|it| matches!(it, Entry::Hit(_))).count();
                let more = next.as_ref().map_or("more", |_| "or more");
                match hits.saturating_sub(self.rows.len()) {
                    0 => String::new(),
                    count => format!(", {count} {more} in Confluence"),
                }
            }
            Remote::Asking => ", looking in Confluence…".into(),
            // The reason is at the end of the list, which can be far below.
            Remote::Failed(Asked::Offline) => ", can't reach Confluence".into(),
            Remote::Failed(Asked::SignIn) => ", not signed in to Confluence".into(),
            Remote::Failed(_) => ", no answer from Confluence".into(),
            Remote::Not => String::new(),
        };
        Some(format!("{here}{there}").into())
    }

    /// What someone has to know about the answer.
    pub fn notes(&self, cx: &App) -> Vec<Note> {
        let note = |text: String, detail: &'static str| Note {
            text: text.into(),
            detail: detail.into(),
            is_problem: false,
            button: None,
        };
        let known = self.finder.read(cx).known();
        let mut notes = Vec::new();
        if known.is_some_and(|it| !it.is_whole) {
            notes.push(note(
                "Still copying. Some results can be missing.".into(),
                "",
            ));
        }
        match self.without_text {
            0 => {}
            count => {
                let what = match count {
                    1 => "1 page was".into(),
                    count => format!("{} pages were", thousands(count as u64)),
                };
                notes.push(note(
                    format!("{what} only searched by title"),
                    "Jirst doesn't have their text yet. Confluence looks in it, below the others.",
                ));
            }
        }
        notes
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let here = self.cursor;
        let mut places = (0..self.entries.len()).filter(|at| self.entries[*at].can_open());
        let to = match &*event.keystroke.key {
            "up" => places.rfind(|at| *at < here),
            "down" => places.find(|at| *at > here),
            "home" => places.next(),
            "end" => places.next_back(),
            _ => return,
        };
        cx.stop_propagation();
        self.cursor = to.unwrap_or(here);
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn row_here(&self) -> Option<Rc<find::Row>> {
        match self.entries.get(self.cursor)? {
            Entry::Hit(row) => Some(row.clone()),
            _ => None,
        }
    }

    fn open(&self, row: &find::Row, how: How, window: &mut Window, cx: &mut App) {
        self.is_left.set(how == How::Here);
        let (of, address) = (row.of.clone(), row.address.clone());
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_found(&of, address.as_deref(), how, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn open_here(&self, how: How, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.row_here() {
            cx.stop_propagation();
            self.open(&row, how, window, cx);
        }
    }

    fn menu(&self, row: &find::Row, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let site = &self.finder.read(cx).site;
        let by_id = |id: u64| format!("{site}/wiki/pages/viewpage.action?pageId={id}");
        let id = match &row.of {
            Of::Content { id, .. } => Some(*id),
            Of::File { page, .. } | Of::Comment { page, .. } => *page,
            Of::Space { .. } => None,
        };
        let Some(url) = row.address.clone().or(id.map(by_id)) else {
            return;
        };
        let link = Link::new(url.into(), false);
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.link_beside(link, Beside::Menu(at), window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    // How it looks.

    fn draw(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.entries.get(at)?.clone();
        let line = h_flex()
            .w_full()
            .h(entry.height(self.width.get()))
            .px_4()
            .gap_2()
            .text_sm();
        let has_cursor = at == self.cursor;
        Some(match entry {
            Entry::Hit(row) => self.draw_hit(at, row, cx),
            Entry::Head => line
                .items_end()
                .pb_1()
                .child(section("Also in Confluence", cx))
                .into_any_element(),
            Entry::Said { .. } => {
                let (text, button) = self.said(cx);
                let button = button.map(|it| {
                    it.tab_stop(has_cursor)
                        .when(has_cursor, |it| it.track_focus(&self.focus))
                });
                line.id("confluence-says")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .test_support()
                    .text_color(cx.roles().text_muted)
                    .child(div().min_w_0().child(name("says", text)))
                    .children(button)
                    .into_any_element()
            }
            Entry::More { of_confluence } => {
                let is_asking = matches!(self.remote, Remote::Here { is_asking, .. } if is_asking);
                let button = Button::new(match of_confluence {
                    true => "more-of-confluence",
                    false => "more-results",
                })
                .small()
                .label("Show more")
                .loading(of_confluence && is_asking)
                .tab_stop(has_cursor)
                .when(has_cursor, |it| it.track_focus(&self.focus))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.cursor = at;
                    this.show_more(of_confluence, cx);
                }));
                let why = match &self.remote {
                    Remote::Here { why: Some(why), .. } if of_confluence => Some(why.to_string()),
                    _ => None,
                };
                let why = why.map(|text| {
                    div()
                        .id("no-more")
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .test_support()
                        .min_w_0()
                        .text_color(cx.roles().text_muted)
                        .child(name("why", text))
                });
                line.child(button).children(why).into_any_element()
            }
        })
    }

    /// What stands in the place of results from Confluence.
    fn said(&self, cx: &mut Context<Self>) -> (SharedString, Option<Button>) {
        let again = |cx: &mut Context<Self>| {
            let again = Button::new("search-again").small().label("Try again");
            again.on_click(cx.listener(|this, _, _, cx| this.try_again(cx)))
        };
        match &self.remote {
            Remote::Failed(Asked::SignIn) => {
                let shell = self.shell.clone();
                let button = Button::new("search-sign-in").small().label("Sign in");
                let button = button.on_click(move |_, _, cx| {
                    let _ = shell.update(cx, |_, cx| cx.emit(ShellEvent::SignInAgain));
                });
                let text = "Sign in again to search in Confluence too.";
                (text.into(), Some(button))
            }
            Remote::Failed(Asked::Offline) => (
                "Can't reach Confluence, so these are only the results on this computer.".into(),
                Some(again(cx)),
            ),
            Remote::Failed(Asked::Refused { messages, .. }) if !messages.is_empty() => {
                (messages.join(" ").into(), None)
            }
            Remote::Here {
                is_asking: false,
                next: Some(_),
                why,
                ..
            } => {
                let text = match why {
                    Some(why) => why.to_string(),
                    None => "Confluence found only things that you have here, so far.".into(),
                };
                let more = Button::new("look-on").small().label("Look further");
                let more = more.on_click(cx.listener(|this, _, _, cx| this.show_more(true, cx)));
                (text.into(), Some(more))
            }
            Remote::Here {
                is_asking: true, ..
            } => ("Looking in Confluence…".into(), None),
            Remote::Failed(why) => (format!("{why}.").replace("..", ".").into(), Some(again(cx))),
            Remote::Here { .. } => ("Confluence found nothing else.".into(), None),
            _ => ("Looking in Confluence…".into(), None),
        }
    }

    fn draw_hit(&self, at: usize, row: Rc<find::Row>, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let has_cursor = at == self.cursor;
        let (icon, kind) = look(&row.of);
        let front = match row.emoji.as_deref().and_then(letters) {
            Some(emoji) => div().child(emoji).into_any_element(),
            None => Icon::new(icon)
                .size_4()
                .text_color(muted)
                .into_any_element(),
        };
        let changed = row.changed.map(date_text);
        let changed = match (changed, &row.by) {
            (Some(at), Some(by)) => Some(format!("{at} by {by}")),
            (at, _) => at,
        };
        let place = row.space.iter().chain(&row.above);
        let place = place.map(String::as_str).collect::<Vec<_>>().join(" / ");
        let title = row.title.text.clone();
        let label = [
            Some(title.clone()),
            Some(kind.into()),
            (!place.is_empty()).then(|| format!("in {place}")),
            changed.as_ref().map(|it| format!("changed {it}")),
        ];
        let label = label.into_iter().flatten().collect::<Vec<_>>().join(", ");
        // In a narrow list, where it is matters more.
        let changed = changed.filter(|_| self.width.get() >= px(480.));
        let about = h_flex()
            .w_full()
            .gap_2()
            .text_xs()
            .line_height(px(16.))
            .text_color(muted)
            .child(div().flex_shrink_0().child(kind))
            .when(!place.is_empty(), |line| {
                line.child(div().min_w_0().child(name("place", place)))
            })
            .children(changed.map(|it| div().flex_shrink_0().ml_auto().child(it)));
        let lines = lines_of(&row, self.width.get());
        let piece = row.piece.as_ref().map(|it| {
            div()
                .w_full()
                .min_w_0()
                .text_color(muted)
                .whitespace_normal()
                .line_clamp(lines)
                .text_ellipsis()
                .child(emphasized(it, cx))
        });
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            // A button makes its lines as low as its letters, which cuts off a "g".
            .line_height(TEXT_LINE)
            .child(
                div()
                    .id("title")
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .child(emphasized(&row.title, cx))
                    .when(title.len() >= LONG_NAME, |line| {
                        line.tooltip(move |window, cx| {
                            Tooltip::new(title.clone()).build(window, cx)
                        })
                    }),
            )
            .child(about)
            .children(piece);
        let (opened, pointed) = (row.clone(), row.clone());
        let button = Button::new(("result", at))
            .ghost()
            .size_full()
            .px_3()
            .justify_start()
            .items_start()
            .py_2()
            .text_sm()
            .tab_stop(has_cursor)
            .when(has_cursor, |it| it.track_focus(&self.focus))
            .accessibility_label(label)
            .child(
                h_flex()
                    .size_full()
                    .items_start()
                    .gap_2()
                    .child(div().flex_shrink_0().w_5().pt_0p5().child(front))
                    .child(text),
            )
            .on_open(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.cursor = at;
                this.open(&opened, How::of(event.modifiers(), cx), window, cx);
            }));
        div()
            .id(("result-row", at))
            .role(Role::ListItem)
            .aria_position_in_set(at)
            .w_full()
            .h(Entry::Hit(row).height(self.width.get()))
            .px_1()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu(&pointed, event.position, window, cx);
                }),
            )
            .when(has_cursor, |line| {
                let below = self.below.clone();
                line.on_prepaint(move |bounds, _, _| below.set(bounds.bottom_left()))
            })
            .child(button)
            .into_any_element()
    }

    /// In the place of the list. `None` when nobody looks for anything.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.search.as_ref()?;
        let finder = self.finder.read(cx);
        let mut button = None;
        let (title, text) = match self.has_answer {
            _ if finder.has_failed || (self.has_failed && !self.has_answer) => {
                let again = Button::new("read-again").small().label("Try again");
                button = Some(again.on_click(cx.listener(|this, _, _, cx| {
                    this.finder.update(cx, |finder, cx| finder.start(cx));
                    this.run(cx);
                })));
                let text = "Jirst couldn't read its copy of Confluence.";
                ("Can't search now", text.into())
            }
            _ if finder.known().is_none() && !finder.is_reading() => (
                "Nothing to search yet",
                "Search works once Jirst has copied something from Confluence.".into(),
            ),
            _ if self.wrong_words().is_some() => {
                let why = self.wrong_words().unwrap_or_default();
                let why = why.trim_end_matches('.');
                ("Can't look for this", format!("{why}.").into())
            }
            // It takes a moment, and then a text would only flash.
            false => return None,
            true => match self.remote {
                Remote::Not => (
                    "Nothing found",
                    "Look for another word, or take a filter away.".into(),
                ),
                _ => {
                    let (text, act) = self.said(cx);
                    button = act;
                    ("Nothing found on this computer", text)
                }
            },
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header);
        let empty = match button {
            Some(button) => empty.content(EmptyContent::new().child(button)),
            None => empty,
        };
        Some(empty.into_any_element())
    }

    /// What is wrong with words in the search field. The page says it itself about a query.
    fn wrong_words(&self) -> Option<&'static str> {
        let is_words = matches!(self.search, Some(Search::Filters(_)));
        Some(self.error.as_ref().filter(|_| is_words)?.message)
    }

    /// For a screen reader, because the keyboard is somewhere else.
    fn heard(&self) -> SharedString {
        if let Some(why) = self.wrong_words() {
            return why.into();
        }
        if self.search.is_none() || !self.has_answer {
            return SharedString::default();
        }
        self.count().unwrap_or("Nothing found".into())
    }
}

/// Asking again gives the same answer.
fn is_refusal(why: &Asked) -> bool {
    matches!(why, Asked::Refused { messages, .. } if !messages.is_empty())
}

/// The icon and the name of what was found.
pub fn look(of: &Of) -> (IconName, &'static str) {
    match of {
        Of::Content { kind, live, .. } => look_of(*kind, *live),
        Of::File { .. } => (IconName::Paperclip, "File"),
        Of::Comment { .. } => (IconName::MessageSquare, "Comment"),
        Of::Space { .. } => (IconName::LayoutGrid, "Space"),
    }
}

fn emphasized(it: &Marked, cx: &App) -> StyledText {
    let style = HighlightStyle {
        color: Some(cx.roles().text),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let marks = it.marks.iter().map(|at| (at.clone(), style));
    StyledText::new(it.text.clone()).with_highlights(marks.collect::<Vec<_>>())
}

#[cfg(test)]
impl Results {
    /// What is in the list, also what is out of sight.
    pub fn titles(&self) -> Vec<String> {
        let rows = self.entries.iter().filter_map(|it| match it {
            Entry::Hit(row) => Some(row.title.text.clone()),
            _ => None,
        });
        rows.collect()
    }

    pub fn at_cursor(&self) -> Option<String> {
        Some(self.row_here()?.title.text.clone())
    }
}

impl Render for Results {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.has_hits() {
            false => self.nothing(cx),
            true => {
                let width = self.width.get();
                let sizes = self.entries.iter();
                let sizes = sizes.map(|it| size(px(0.), it.height(width)));
                let rows = v_virtual_list(
                    cx.entity(),
                    "result-rows",
                    Rc::new(sizes.collect()),
                    |this, range: Range<usize>, _, cx| {
                        stay_in_view(&mut this.cursor, &range, this.entries.len());
                        this.fix_cursor();
                        range.filter_map(|at| this.draw(at, cx)).collect::<Vec<_>>()
                    },
                );
                let list = div()
                    .id("results")
                    .role(Role::List)
                    .aria_label("Results")
                    .aria_size_of_set(self.entries.len())
                    .key_context(LIST)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_action(cx.listener(|this, _: &OpenAtSide, window, cx| {
                        this.open_here(How::Side, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &OpenInTab, window, cx| {
                        this.open_here(How::Tab(InTab::Behind), window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &LinkMenu, window, cx| {
                        if let Some(row) = this.row_here() {
                            cx.stop_propagation();
                            let at = this.below.get();
                            this.menu(&row, at, window, cx);
                        }
                    }))
                    .test_support()
                    .size_full()
                    .child(rows.size_full().pt_1().pb_4().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll);
                Some(list.into_any_element())
            }
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        div()
            .relative()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .children(body)
            .child(
                div()
                    .absolute()
                    .size_0()
                    .overflow_hidden()
                    .child(LiveRegion::new("results-said", self.heard())),
            )
    }
}

impl Shell {
    /// Where the keyboard was in a list of results, or of labels, when someone opened one of them.
    pub(crate) fn back_in_results(&self, cx: &App) -> Option<FocusHandle> {
        let view = self.screens.view()?;
        if let Ok(page) = view.clone().downcast::<SearchPage>() {
            return page.read(cx).results().read(cx).come_back();
        }
        view.downcast::<Labels>().ok()?.read(cx).come_back(cx)
    }

    /// Opens something that a search found.
    pub(crate) fn open_found(
        &mut self,
        of: &Of,
        address: Option<&str>,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, goal) = match of {
            Of::Content { id, .. } => (*id, None),
            // Over the page that it is on.
            Of::File {
                id,
                page: Some(page),
            } => (*page, Some(Goal::File(id.clone()))),
            Of::Comment {
                id,
                page: Some(page),
            } => (*page, Some(Goal::Comment(*id))),
            Of::Space { key } => {
                let known = self.wiki.finder.read(cx).known();
                let space = known.and_then(|it| it.space_with_key(key));
                match (space.map(|it| it.id.to_string()), address) {
                    // It has no place at the side.
                    (Some(space), _) => self.go_how(how, window, cx, |shell, window, cx| {
                        shell.go(Screen::Wiki(WikiScreen::Space { space }), window, cx);
                    }),
                    (None, Some(address)) => {
                        let link = Link::new(address.to_string().into(), false);
                        self.follow_link(&link, how, window, cx);
                    }
                    (None, None) => {}
                }
                return;
            }
            _ => {
                if let Some(address) = address {
                    let link = Link::new(address.to_string().into(), false);
                    self.follow_link(&link, how, window, cx);
                }
                return;
            }
        };
        self.open_content(id, goal, how, Where::Main, window, cx);
    }
}
