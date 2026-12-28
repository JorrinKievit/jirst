//! Action items: what this person has to do and what they gave others, and those of a space, a page
//! or someone else. Their own come from the copy. The others are asked while someone looks.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Role, ScrollHandle,
    ScrollStrategy, SharedString, Task, UniformListScrollHandle, WeakEntity, Window,
    accesskit::Toggled,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div, point,
    prelude::*,
    px, uniform_list,
};
use jirst_core::{
    search::fold,
    store::StoreError,
    wiki::{
        Asked, Of, Store, Task as ActionItem, WikiCommand, WikiEvent,
        links::link_to,
        macros::Reach,
        tasks::{TaskKey, TaskRow, Tick},
    },
};

use super::{
    actions::{no_change, plainly},
    copy::WikiCopy,
    drafts::untitled,
    links::{How, Link, with_shell},
    owner,
    page::{Goal, Where},
    pick::{self, Choice, Found, Look, Source},
    screens::WikiScreen,
    side::Side,
    space::{COPYING, message},
};
use crate::{
    for_you::WIDEST,
    palette::Command,
    panel::rich_text::Beside,
    releases,
    screens::{Screen, counted_tabs},
    shell::{Shell, ago},
    shortcuts::LIST,
    theme::{ActiveRoles, raised_shadow, ring},
    ui::{Hint, Note, chosen, name, notes_below, section},
};

/// Every row has this height, so a long list only draws what is in view.
const ROW: Pixels = px(48.);
/// How often Confluence is asked again while someone looks.
const ROUND: Duration = Duration::from_secs(60);
/// While much changes, such as during the first copy, the copy is read at most this often.
const REST: Duration = Duration::from_secs(1);
/// The most letters of an action item in a message.
const SHORT: usize = 60;

pub const NO_ID: &str = "Confluence has no id for this action item. Tick it in the editor";
const OVERDUE: &str = "Overdue";
const DUE: &str = "Due";
const NO_DATE: &str = "No date";

/// Whose list it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Whose {
    Mine,
    Of(Of),
}

impl Whose {
    pub fn of(screen: &WikiScreen) -> Option<Whose> {
        Some(match screen {
            WikiScreen::Tasks => Whose::Mine,
            WikiScreen::SpaceTasks { space } => Whose::Of(Of::Space(space.parse().ok()?)),
            WikiScreen::PageTasks { id } => Whose::Of(Of::Page(id.parse().ok()?)),
            WikiScreen::PersonTasks { id } => Whose::Of(Of::Person(id.clone())),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Assigned,
    Created,
}

impl Tab {
    const ALL: [Tab; 2] = [Tab::Assigned, Tab::Created];

    fn name(self) -> &'static str {
        match self {
            Tab::Assigned => "Assigned to me",
            Tab::Created => "Created by me",
        }
    }
}

#[derive(Clone, PartialEq)]
enum Line {
    Heading(&'static str),
    Task(Arc<TaskRow>),
}

impl Line {
    fn row(&self) -> Option<&Arc<TaskRow>> {
        match self {
            Line::Heading(_) => None,
            Line::Task(row) => Some(row),
        }
    }

    fn id(&self) -> Result<u64, &'static str> {
        match self {
            Line::Heading(name) => Err(name),
            Line::Task(row) => Ok(row.task.id),
        }
    }
}

/// What the copy says.
struct Read {
    rows: Vec<Arc<TaskRow>>,
    ticks: HashMap<TaskKey, Tick>,
    /// Sync asked for those of this person at least once.
    is_known: bool,
    is_copied: bool,
    /// What the space, page or person is called.
    about: Option<String>,
}

impl Read {
    fn new(
        store: &Store,
        whose: &Whose,
        asked: Option<Vec<ActionItem>>,
    ) -> Result<Read, StoreError> {
        let is_mine = asked.is_none();
        let tasks = match asked {
            None => store.tasks()?,
            Some(mut tasks) => {
                store.lay_ticks(&mut tasks)?;
                tasks
            }
        };
        let mut rows = store.task_rows(tasks)?;
        let about = match whose {
            Whose::Mine => None,
            Whose::Of(of) => {
                if is_mine {
                    rows.retain(|it| is_of(it, of));
                }
                match of {
                    Of::Space(id) => store.space(*id)?.map(|it| it.name),
                    Of::Page(id) => store.content(*id)?.map(|it| it.title),
                    Of::Person(id) | Of::Me(id) => store.person(id)?,
                }
            }
        };
        Ok(Read {
            rows: rows.into_iter().map(Arc::new).collect(),
            ticks: store.ticks()?,
            is_known: store.knows_tasks()?,
            is_copied: store.is_copied()?,
            about,
        })
    }
}

fn is_of(row: &TaskRow, of: &Of) -> bool {
    match of {
        Of::Space(id) => row.on.as_ref().is_some_and(|it| it.space == *id),
        Of::Page(id) => row.task.page == *id,
        Of::Person(id) | Of::Me(id) => row.task.assigned.as_ref() == Some(id),
    }
}

/// Why this person can't tick it.
fn no_tick(row: &TaskRow) -> Option<&'static str> {
    match &row.on {
        None => Some("Jirst doesn't have the page of this one yet"),
        Some(_) if row.task.local.is_empty() => Some(NO_ID),
        Some(page) => no_change(page),
    }
}

pub struct TasksPage {
    whose: Whose,
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    /// The account.
    me: String,
    tab: Tab,
    is_done: bool,
    /// What Confluence said about a list that isn't this person's own.
    asked: Option<Vec<ActionItem>>,
    trouble: Option<Asked>,
    asking: Option<Task<()>>,
    /// `None` until the copy was read.
    read: Option<Read>,
    has_no_copy: bool,
    unread: Option<SharedString>,
    lines: Vec<Line>,
    /// Rows that came while the pointer was on the ones on screen. They would move those.
    held: Option<Vec<Line>>,
    /// Something can't be seen any more, or someone asked for another list. That doesn't wait for
    /// the pointer.
    moves: bool,
    /// Those that were ticked since the list opened, with when they were done before that. They keep
    /// their place, so another press takes it back.
    kept: HashMap<u64, Option<DateTime<Utc>>>,
    /// Ticks that the copy doesn't have yet, each with the number of its press.
    unsaved: HashMap<TaskKey, (bool, u64)>,
    presses: u64,
    /// These are in the copy since a read began, so the next one has them.
    saved: Vec<(TaskKey, u64)>,
    /// The ticks that waited at the last read.
    waited: HashMap<TaskKey, bool>,
    cursor: Option<u64>,
    /// `cursor`, or the first row. For drawing.
    here: Option<u64>,
    has_ring: bool,
    /// Where the bottom of that row is, for its menu.
    below: Rc<Cell<Point<Pixels>>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    tabs_scroll: ScrollHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    reading: Option<Task<()>>,
    reads_again: bool,
    _rounds: Task<()>,
}

impl Focusable for TasksPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TasksPage {
    pub fn new(whose: Whose, shell: &Shell, cx: &mut Context<Shell>) -> Entity<TasksPage> {
        let (weak, copy) = (cx.weak_entity(), shell.wiki.copy.clone());
        let me = shell.session().account.account_id.clone();
        cx.new(|cx| {
            let mut page = TasksPage {
                whose,
                shell: weak,
                copy,
                me,
                tab: Tab::Assigned,
                is_done: false,
                asked: None,
                trouble: None,
                asking: None,
                read: None,
                has_no_copy: false,
                unread: None,
                lines: Vec::new(),
                held: None,
                moves: false,
                kept: HashMap::new(),
                unsaved: HashMap::new(),
                presses: 0,
                saved: Vec::new(),
                waited: HashMap::new(),
                cursor: None,
                here: None,
                has_ring: false,
                below: Rc::default(),
                focus: cx.focus_handle().tab_stop(true),
                scroll: UniformListScrollHandle::new(),
                tabs_scroll: ScrollHandle::new(),
                bounds: Rc::default(),
                reading: None,
                reads_again: false,
                _rounds: Task::ready(()),
            };
            page.show(cx);
            page
        })
    }

    // Reading and asking.

    /// It comes on the screen, for the first time or again.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.kept.clear();
        self.arrange_now(cx);
        self.moves = true;
        self.read_copy(cx);
        self._rounds = cx.spawn(async move |this, cx| {
            loop {
                let is_shown = this.update(cx, |this, cx| {
                    let is_shown = this.is_shown(cx);
                    if is_shown {
                        this.ask(cx);
                    }
                    is_shown
                });
                if !is_shown.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(ROUND).await;
            }
        });
    }

    fn is_shown(&self, cx: &Context<Self>) -> bool {
        let shell = self.shell.upgrade();
        shell.is_some_and(|it| it.read(cx).tasks_page().as_ref() == Some(&cx.entity()))
    }

    /// Asks Confluence what there is now. An older question doesn't count any more.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        let of = match &self.whose {
            Whose::Mine => {
                if let Some(sync) = shell.sync.as_ref().and_then(|it| it.wiki()) {
                    sync.look(WikiCommand::Tasks);
                }
                return;
            }
            Whose::Of(of) => of.clone(),
        };
        let Some(around) = shell.ask_around() else {
            self.trouble = Some(Asked::Offline);
            return cx.notify();
        };
        let mut away = self.copy.away();
        let asking = cx.background_spawn(async move {
            let tasks = around.tasks(&of)?;
            let ids = tasks.iter();
            let ids = ids.flat_map(|it| [&it.assigned, &it.by, &it.done_by]);
            let mut ids: HashSet<String> = ids.flatten().cloned().collect();
            ids.extend(match &of {
                Of::Person(id) => Some(id.clone()),
                _ => None,
            });
            if let Ok(Some(known)) = away.read(Store::people) {
                known.iter().for_each(|it| _ = ids.remove(&it.0));
            }
            let ids: Vec<String> = ids.into_iter().collect();
            // Without their names the list is still worth it.
            if !ids.is_empty()
                && let Ok(accounts) = around.accounts(&ids)
            {
                let _ = away.with(|store| store.put_accounts(&accounts));
            }
            Ok(tasks)
        });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                match answer {
                    Ok(tasks) => {
                        // The first answer takes the place of what the copy had.
                        this.moves |= this.asked.is_none();
                        (this.asked, this.trouble) = (Some(tasks), None);
                    }
                    Err(why) => {
                        // Nothing of what this person may not see stays.
                        if matches!(why, Asked::Gone | Asked::NotAllowed) {
                            this.asked = None;
                            this.moves = true;
                        }
                        this.trouble = Some(why);
                    }
                }
                this.read_copy(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn read_copy(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        for (key, press) in self.saved.drain(..) {
            if self.unsaved.get(&key).is_some_and(|it| it.1 == press) {
                self.unsaved.remove(&key);
            }
        }
        let (whose, asked) = (self.whose.clone(), self.asked.clone());
        let read = move |store: &Store| Read::new(store, &whose, asked);
        let read = self.copy.read_soon(read, cx);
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
                    this.read_copy(cx);
                }
            });
        }));
    }

    fn take(&mut self, read: Result<Option<Read>, StoreError>, cx: &mut Context<Self>) {
        (self.unread, self.has_no_copy) = (None, false);
        match read {
            Ok(Some(mut read)) => {
                self.settle(&mut read, cx);
                let now = Utc::now();
                for row in &mut read.rows {
                    if let Some((done, _)) = self.unsaved.get(&row.task.key()) {
                        Arc::make_mut(row).task.set_done(*done, now);
                    }
                }
                self.read = Some(read);
            }
            Ok(None) => (self.read, self.has_no_copy) = (None, true),
            // What is here can have something that this person can't see any more.
            Err(error) => (self.read, self.unread) = (None, Some(error.to_string().into())),
        }
        let moves = self.moves;
        self.arrange(cx);
        self.moves = moves && self.reads_again;
    }

    /// Confluence got ticks since the last read, and what it said about them is from before that.
    fn settle(&mut self, read: &mut Read, cx: &mut Context<Self>) {
        let waits = read.ticks.iter().filter(|it| !it.1.is_stopped);
        let waits: HashMap<_, _> = waits.map(|(key, it)| (key.clone(), it.done)).collect();
        let before = std::mem::replace(&mut self.waited, waits);
        let mut gone = before;
        gone.retain(|key, _| !read.ticks.contains_key(key));
        let Some(asked) = self.asked.as_mut().filter(|_| !gone.is_empty()) else {
            return;
        };
        let now = Utc::now();
        for task in asked {
            if let Some(done) = gone.get(&task.key()) {
                task.set_done(*done, now);
            }
        }
        for row in &mut read.rows {
            if let Some(done) = gone.get(&row.task.key()) {
                Arc::make_mut(row).task.set_done(*done, now);
            }
        }
        // Someone can have taken one back too, so Confluence says how it is.
        self.ask(cx);
    }

    /// News from sync. What isn't on the screen reads itself again when it is.
    pub fn hear(&mut self, event: &WikiEvent, is_shown: bool, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Gone(ids) => {
                self.moves = true;
                let is_left = |task: &ActionItem| !ids.contains(&task.page);
                if let Some(asked) = &mut self.asked {
                    asked.retain(is_left);
                }
                if let Some(read) = &mut self.read {
                    read.rows.retain(|it| is_left(&it.task));
                }
                if matches!(&self.whose, Whose::Of(Of::Page(id)) if ids.contains(id)) {
                    self.trouble = Some(Asked::Gone);
                }
                self.arrange(cx);
            }
            WikiEvent::Unreadable { .. } => self.moves = true,
            WikiEvent::Tasks
            | WikiEvent::Edits
            | WikiEvent::Changed(_)
            | WikiEvent::Tree(_)
            | WikiEvent::Spaces
            | WikiEvent::People
            | WikiEvent::Progress { .. } => {}
            _ => return,
        }
        // An old answer has to know what is ticked elsewhere, also when that arrives before this
        // list shows again.
        if is_shown || matches!(event, WikiEvent::Edits) && self.asked.is_some() {
            self.read_copy(cx);
        }
    }

    // The rows.

    fn is_in(&self, tab: Tab, row: &TaskRow) -> bool {
        let who = match (&self.whose, tab) {
            (Whose::Of(_), _) => return true,
            (Whose::Mine, Tab::Assigned) => &row.task.assigned,
            (Whose::Mine, Tab::Created) => &row.task.by,
        };
        who.as_ref() == Some(&self.me)
    }

    fn make_lines(&self) -> Vec<Line> {
        let rows = self.read.iter().flat_map(|it| &it.rows);
        let fits = |it: &&Arc<TaskRow>| {
            let is_kept = self.kept.contains_key(&it.task.id);
            self.is_in(self.tab, it) && (it.task.done == self.is_done || is_kept)
        };
        let mut rows: Vec<&Arc<TaskRow>> = rows.filter(fits).collect();
        if self.is_done {
            let done_at = |it: &Arc<TaskRow>| {
                let kept = self.kept.get(&it.task.id).copied();
                kept.unwrap_or(it.task.done_at)
            };
            // Those that were open when someone ticked them stay behind the others.
            rows.sort_by_key(|it| (std::cmp::Reverse(done_at(it)), it.task.id));
            return rows.into_iter().cloned().map(Line::Task).collect();
        }
        let today = Local::now().date_naive();
        rows.sort_by_key(|it| (it.day.is_none(), it.day, it.task.at, it.task.id));
        let mut lines = Vec::new();
        let mut last = None;
        for row in rows {
            let part = match row.day {
                Some(day) if day < today => OVERDUE,
                Some(_) => DUE,
                None => NO_DATE,
            };
            if last.replace(part) != Some(part) {
                lines.push(Line::Heading(part));
            }
            lines.push(Line::Task(row.clone()));
        }
        lines
    }

    /// How many are open.
    fn open_in(&self, tab: Tab) -> Option<usize> {
        let read = self.read.as_ref().filter(|it| it.is_known)?;
        let rows = read.rows.iter();
        let count = rows.filter(|it| !it.task.done && self.is_in(tab, it));
        Some(count.count()).filter(|it| *it > 0)
    }

    fn arrange_now(&mut self, cx: &mut Context<Self>) {
        self.moves = true;
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let lines = self.make_lines();
        let ids = |lines: &[Line]| lines.iter().map(Line::id).collect::<Vec<_>>();
        let is_free = std::mem::take(&mut self.moves) || self.lines.is_empty();
        if is_free || ids(&lines) == ids(&self.lines) {
            self.put(lines);
        } else {
            // The rows stay where they are, and still show what is ticked by now.
            let rows = self.read.iter().flat_map(|it| &it.rows);
            let new: HashMap<u64, _> = rows.map(|it| (it.task.id, it)).collect();
            for line in &mut self.lines {
                if let Line::Task(row) = line
                    && let Some(new) = new.get(&row.task.id)
                {
                    *row = Arc::clone(new);
                }
            }
            self.held = Some(lines);
        }
        cx.notify();
    }

    fn put(&mut self, lines: Vec<Line>) {
        self.held = None;
        // Where the keyboard was, when its row goes.
        let was = self.at_cursor().unwrap_or_default();
        self.lines = lines;
        let is_there = |id: u64| self.lines.iter().any(|it| it.id() == Ok(id));
        if self.cursor.is_some_and(|id| !is_there(id)) {
            let next = self.lines.iter().skip(was);
            let mut next = next.chain(self.lines.iter().rev());
            self.cursor = next.find_map(|it| it.id().ok());
        }
    }

    fn show_held(&mut self) {
        if let Some(lines) = self.held.take() {
            self.put(lines);
        }
    }

    fn at_cursor(&self) -> Option<usize> {
        let at = |id: u64| self.lines.iter().position(|it| it.id() == Ok(id));
        let first = || self.lines.iter().position(|it| it.id().is_ok());
        self.cursor.and_then(at).or_else(first)
    }

    // What someone does.

    fn choose(&mut self, tab: Tab, is_done: bool, cx: &mut Context<Self>) {
        if (self.tab, self.is_done) == (tab, is_done) {
            return;
        }
        (self.tab, self.is_done) = (tab, is_done);
        self.cursor = None;
        self.kept.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.arrange_now(cx);
    }

    /// It shows at once and stays in its place.
    fn tick(&mut self, id: u64, cx: &mut Context<Self>) {
        self.cursor = Some(id);
        cx.notify();
        let mut rows = self.read.iter_mut().flat_map(|it| &mut it.rows);
        let Some(row) = rows.find(|it| it.task.id == id) else {
            // It still shows while the pointer is on the rows.
            return self.say("This action item isn't there any more", cx);
        };
        let row = Arc::make_mut(row);
        if let Some(why) = no_tick(row) {
            return self.say(why, cx);
        }
        let (key, done, words) = (row.task.key(), !row.task.done, row.words.clone());
        self.kept.entry(id).or_insert(row.task.done_at);
        row.task.set_done(done, Utc::now());
        self.presses += 1;
        let press = self.presses;
        self.unsaved.insert(key.clone(), (done, press));
        self.arrange(cx);
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let ticking = shell.update(cx, |shell, cx| {
                shell.tick_task(key.clone(), done, &words, cx)
            });
            let is_ticked = match ticking {
                Ok(ticking) => ticking.await,
                Err(_) => false,
            };
            let _ = this.update(cx, |this, cx| {
                if is_ticked {
                    // It can be in Confluence before the next read, and then it isn't waiting any more.
                    this.waited.insert(key.clone(), done);
                }
                // Ticked or not, the copy knows it now. A read that began before that doesn't.
                this.saved.push((key, press));
                this.read_copy(cx);
            });
        })
        .detach();
    }

    fn say(&self, text: &'static str, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.say(text.into(), cx));
        });
    }

    fn open(&mut self, row: &TaskRow, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(row.task.id);
        cx.notify();
        let id = row.task.page;
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_content(id, None::<Goal>, how, Where::Main, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    /// The ways to open its page.
    fn open_menu(
        &mut self,
        row: &TaskRow,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some(row.task.id);
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        cx.notify();
        let (copy, id) = (self.copy.clone(), row.task.page);
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let site = &shell.session().credentials.site;
            let url = copy.read(|store| {
                let Some(content) = store.content(id)? else {
                    return Ok(None);
                };
                let space = store.space(content.space)?;
                Ok(space.and_then(|it| link_to(site, &it.key, &content, None, None)))
            });
            match url.ok().flatten().flatten() {
                Some(url) => {
                    let link = Link::new(String::from(url).into(), false);
                    shell.link_beside(link, Beside::Menu(at), window, cx);
                }
                None => shell.inform("Jirst doesn't have this page yet".into(), cx),
            }
        };
        with_shell(&self.shell, open, window, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // On the box of a row these press that.
        if !self.focus.is_focused(window) {
            return;
        }
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let Some(here) = self.at_cursor() else { return };
        let Some(row) = self.lines[here].row().cloned() else {
            return;
        };
        let is_plain = !(held.control || held.alt || held.platform || held.shift);
        let mut places = (0..self.lines.len()).filter(|at| self.lines[*at].row().is_some());
        let to = match key {
            "enter" => {
                cx.stop_propagation();
                return self.open(&row, How::of(held, cx), window, cx);
            }
            "space" if is_plain => {
                cx.stop_propagation();
                return self.tick(row.task.id, cx);
            }
            "menu" => {
                cx.stop_propagation();
                return self.open_menu(&row, self.below.get(), window, cx);
            }
            "f10" if held.shift => {
                cx.stop_propagation();
                return self.open_menu(&row, self.below.get(), window, cx);
            }
            _ if !is_plain => return,
            "up" => places.rfind(|at| *at < here),
            "down" => places.find(|at| *at > here),
            "home" => places.next(),
            "end" => places.next_back(),
            _ => return,
        };
        cx.stop_propagation();
        let to = to.unwrap_or(here);
        self.cursor = self.lines[to].id().ok();
        // With the first row its heading comes into view too.
        let is_first = self.lines[..to].iter().all(|it| it.row().is_none());
        let to = if is_first { 0 } else { to };
        self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    // How it looks.

    /// Below the words: where it is, and for and from whom.
    fn about(&self, row: &TaskRow) -> String {
        let is_page = matches!(self.whose, Whose::Of(Of::Page(_)));
        let mut all = Vec::new();
        match &row.on {
            _ if is_page => {}
            Some(page) => {
                all.push(untitled(&page.title).to_string());
                let is_space = matches!(self.whose, Whose::Of(Of::Space(_)));
                all.extend(row.space.clone().filter(|_| !is_space));
            }
            None => all.push("A page that Jirst doesn't have yet".into()),
        }
        let who = |id: &Option<String>, name: &Option<String>| match (id, name) {
            (Some(id), _) if *id == self.me => Some("you".to_string()),
            (Some(_), Some(name)) => Some(name.clone()),
            (Some(_), None) => Some("someone".into()),
            (None, _) => None,
        };
        let task = &row.task;
        let is_for = who(&task.assigned, &row.assigned);
        let is_known = match &self.whose {
            Whose::Mine => self.tab == Tab::Assigned,
            Whose::Of(of) => matches!(of, Of::Person(_)),
        };
        if !is_known {
            all.push(match is_for {
                Some(name) => format!("for {name}"),
                None => "for nobody".into(),
            });
        }
        let is_mine = self.whose == Whose::Mine && self.tab == Tab::Created;
        let by = who(&task.by, &row.by).filter(|_| !is_mine);
        all.extend(by.map(|it| format!("from {it}")));
        if let (true, Some(at)) = (task.done, task.done_at) {
            let by = who(&task.done_by, &row.done_by);
            let by = by.map(|it| format!(" by {it}")).unwrap_or_default();
            all.push(format!("done {}{by}", ago(at, Utc::now())));
        }
        all.join(" · ")
    }

    fn draw_line(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(line) = self.lines.get(at) else {
            return div().into_any_element();
        };
        let line_box = h_flex().w_full().h(ROW).max_w(WIDEST).px_2();
        let row = match line {
            Line::Heading(name) => {
                let heading = section(*name, cx)
                    .id(SharedString::from(format!("part-{name}")))
                    .role(Role::Heading)
                    .aria_label(*name)
                    .test_support();
                let line = line_box.items_end().px_4().pb_1p5();
                return line.child(heading).into_any_element();
            }
            Line::Task(row) => row.clone(),
        };
        let roles = cx.roles();
        let (id, is_done) = (row.task.id, row.task.done);
        let is_here = self.here == Some(id);
        let has_ring = self.has_ring && is_here;
        let words = match row.words.is_empty() {
            true => SharedString::from("Without words"),
            false => row.words.clone().into(),
        };
        let about = self.about(&row);
        let is_late = row.is_late(Local::now().date_naive());
        let state = if is_done { "done" } else { "to do" };
        let mut label = format!("{words}, {state}");
        if let Some(day) = row.day {
            label += &format!(", due {}", releases::date(day));
        }
        if is_late {
            label += ", overdue";
        }
        label += &format!(", {about}");
        let why = no_tick(&row);
        let (icon, colour) = match (is_done, why) {
            (true, None) => (IconName::SquareCheck, roles.accent_text),
            (false, None) => (IconName::Square, roles.line_input),
            (true, Some(_)) => (IconName::SquareCheck, roles.text_muted),
            (false, Some(_)) => (IconName::Square, roles.text_muted),
        };
        let mark = h_flex()
            .id(SharedString::from(format!("tick-{id}")))
            .role(Role::CheckBox)
            .aria_label(words.clone())
            .aria_toggled(match is_done {
                true => Toggled::True,
                false => Toggled::False,
            })
            .flex_shrink_0()
            .size_8()
            .justify_center()
            .rounded(cx.theme().radius)
            .when(why.is_none(), |it| {
                it.cursor_pointer().hover(move |it| it.bg(roles.hover))
            })
            .when_some(why, |it, why| {
                it.aria_description(why).tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(why).build(window, cx)
                })
            })
            .child(Icon::new(icon).size_4().text_color(colour))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // The arrows go on from here.
                this.focus.focus(window, cx);
                this.tick(id, cx);
            }))
            .test_support();
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .when(is_done, |it| it.text_color(roles.text_muted))
                    .child(name("words", words)),
            )
            .child(
                div()
                    .text_xs()
                    // Otherwise it cuts the tails of letters.
                    .line_height(px(16.))
                    .text_color(roles.text_muted)
                    .child(name("about", about)),
            );
        // As wide in each row, so they line up.
        let day = div()
            .flex_shrink_0()
            .w(px(88.))
            .text_right()
            .text_xs()
            .text_color(match is_late {
                true => roles.danger,
                false => roles.text_muted,
            })
            .children(row.day.map(releases::date));
        let (opened, pointed) = (row.clone(), row.clone());
        let below = self.below.clone();
        let (hover, down) = (roles.hover, roles.pressed);
        let pressed = h_flex()
            .id(SharedString::from(format!("task-{id}")))
            .role(Role::Button)
            .aria_label(label)
            .flex_1()
            .min_w_0()
            .h_full()
            .px_2()
            .gap_3()
            .rounded(cx.theme().radius)
            .text_sm()
            .cursor_pointer()
            .hover(move |it| it.bg(hover))
            .active(move |it| it.bg(down))
            .when(has_ring, |it| {
                // The shadow fills what is see-through, so it needs a background.
                it.aria_active_descendant()
                    .bg(roles.page)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .when(is_here, |it| {
                it.on_prepaint(move |bounds, _, _| {
                    below.set(bounds.bottom_left() + point(px(24.), px(0.)));
                })
            })
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.open(&opened, How::of(click.modifiers(), cx), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    this.open_menu(&pointed, press.position, window, cx);
                }),
            )
            .test_support()
            .child(text)
            .child(day);
        // Room for the ring around a row.
        let line = line_box.py_0p5().gap_1();
        line.child(mark).child(pressed).into_any_element()
    }

    /// What the space, page or person of the list is called.
    fn subject(&self) -> SharedString {
        let about = self.read.as_ref().and_then(|it| it.about.as_deref());
        match &self.whose {
            Whose::Mine => "My tasks".into(),
            Whose::Of(Of::Page(_)) => about.map_or("A page".into(), untitled),
            Whose::Of(Of::Space(_)) => about.unwrap_or("A space").to_string().into(),
            Whose::Of(Of::Person(_) | Of::Me(_)) => about.unwrap_or("Someone").to_string().into(),
        }
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let subject = self.subject();
        let shell = self.shell.clone();
        let whose = Button::new("tasks-of")
            .max_w(px(260.))
            .accessibility_label(format!("Tasks of: {subject}"))
            .dropdown_caret(true)
            .child(div().min_w_0().child(name("whose", subject)))
            .hint("Choose whose tasks to see")
            .dropdown_menu(move |menu, _, _| {
                type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);
                let all: [(&str, IconName, Act); 3] = [
                    ("My tasks", IconName::User, |shell, window, cx| {
                        shell.go(Screen::Wiki(WikiScreen::Tasks), window, cx);
                    }),
                    ("Of someone…", IconName::Users, choose_person),
                    ("In a space…", IconName::BookOpen, choose_space),
                ];
                all.into_iter().fold(menu, |menu, (name, icon, act)| {
                    let shell = shell.clone();
                    let item = PopupMenuItem::new(name).icon(icon);
                    // After the menu gave the keyboard back.
                    menu.item(item.on_click(move |_, window, cx| {
                        with_shell(&shell, act, window, cx);
                    }))
                })
            });
        let tabs = (self.whose == Whose::Mine).then(|| {
            let names = Tab::ALL.map(|it| (it.name(), self.open_in(it)));
            let on = Tab::ALL.iter().position(|it| *it == self.tab);
            let page = cx.weak_entity();
            let open = move |at: usize, _: &mut Window, cx: &mut App| {
                let _ = page.update(cx, |page, cx| page.choose(Tab::ALL[at], page.is_done, cx));
            };
            let scroll = &self.tabs_scroll;
            let surface = cx.roles().page;
            let tabs = counted_tabs("Tasks", names.into_iter(), on, open, scroll, surface, cx);
            // The names line up with the title.
            div()
                .min_w_0()
                .flex_1()
                .flex_basis(px(260.))
                .ml_neg_4()
                .child(tabs)
        });
        let state = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let is_on = on == self.is_done;
            let button = Button::new(id).ghost().small().label(label).toggled(is_on);
            chosen(button, is_on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.choose(this.tab, on, cx)))
        };
        let states = h_flex()
            .id("tasks-state")
            .role(Role::Group)
            .aria_label("Which tasks")
            .gap_0p5()
            .child(state("tasks-open", "To do", false, cx))
            .child(state("tasks-done", "Done", true, cx));
        h_flex()
            .flex_shrink_0()
            .w_full()
            .max_w(WIDEST)
            .px_4()
            .pb_2()
            .gap_x_3()
            .gap_y_1()
            // What doesn't fit goes to a second line.
            .flex_wrap()
            .children(tabs)
            .child(states)
            .child(whose)
    }

    /// In the place of the rows. `None` until there is something to say.
    fn nothing(&self) -> Option<(SharedString, SharedString)> {
        let say =
            |title: &str, text: &str| Some((title.to_string().into(), text.to_string().into()));
        if let Some(why) = &self.unread {
            return say("Jirst can't read its copy of Confluence", why);
        }
        if self.has_no_copy {
            let text = "Your tasks show up here when Jirst has copied them.";
            return say("Nothing here yet", text);
        }
        let read = self.read.as_ref()?;
        if let (Whose::Of(_), None) = (&self.whose, &self.asked) {
            return match &self.trouble {
                None => say("Asking Confluence…", "Its tasks show up here in a moment."),
                Some(why @ (Asked::Gone | Asked::NotAllowed)) => {
                    say("Nothing to see here", &format!("{why}."))
                }
                Some(why) => say(
                    "Jirst can't get these tasks now",
                    &match self.is_done {
                        true => format!("{why}. None that you have or gave is done."),
                        false => format!("{why}. You have or gave nothing open here."),
                    },
                ),
            };
        }
        if self.whose == Whose::Mine {
            if !read.is_known {
                return say(
                    "Your tasks aren't here yet",
                    "Jirst gets them from Confluence.",
                );
            }
            // Sync leaves out one whose page the copy doesn't have.
            if !read.is_copied {
                return say("Still copying", "More can come.");
            }
        }
        match (&self.whose, self.tab, self.is_done) {
            (_, _, true) => match &self.trouble {
                Some(why) if self.whose != Whose::Mine => say(
                    "Nothing done yet",
                    &format!("That was the last answer. {why}."),
                ),
                _ => say("Nothing done yet", "What is ticked shows up here."),
            },
            (Whose::Mine, Tab::Assigned, _) => say(
                "You have nothing to do",
                "Action items on a page that mention you show up here.",
            ),
            (Whose::Mine, Tab::Created, _) => say(
                "Nothing that you gave is open",
                "Action items that you put on a page show up here.",
            ),
            (Whose::Of(_), ..) => match &self.trouble {
                Some(why) => say(
                    "Nothing to do here",
                    &format!("That was the last answer. {why}."),
                ),
                None => say(
                    "Nothing to do here",
                    &format!("{} has no open action items.", self.subject()),
                ),
            },
        }
    }

    fn notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let note = |text: SharedString, detail: SharedString, button| Note {
            text,
            detail,
            is_problem: false,
            button,
        };
        if self.lines.is_empty() {
            return Vec::new();
        }
        let again = |cx: &mut Context<Self>| Some(self.again(cx).link().xsmall());
        if let (Whose::Of(_), is_asked, trouble) =
            (&self.whose, self.asked.is_some(), &self.trouble)
        {
            return match (is_asked, trouble) {
                (true, None) => Vec::new(),
                (true, Some(why)) => vec![Note {
                    is_problem: true,
                    ..note(
                        format!("Not up to date: {why}").into(),
                        "".into(),
                        again(cx),
                    )
                }],
                (false, None) => vec![note(
                    "Only tasks that you have or gave, until Confluence answers".into(),
                    "".into(),
                    None,
                )],
                (false, Some(why)) => vec![Note {
                    is_problem: true,
                    ..note(
                        "Only tasks that you have or gave".into(),
                        format!("{why}.").into(),
                        again(cx),
                    )
                }],
            };
        }
        let is_partial = self.read.as_ref().is_some_and(|it| !it.is_copied);
        let partial = is_partial.then(|| note(COPYING.into(), "More can come.".into(), None));
        partial.into_iter().collect()
    }

    fn again(&self, cx: &mut Context<Self>) -> Button {
        Button::new("ask-again")
            .label("Try again")
            .on_click(cx.listener(|this, _, window, cx| {
                // The button goes.
                this.focus.focus(window, cx);
                this.trouble = None;
                this.ask(cx);
                this.read_copy(cx);
            }))
    }
}

impl Render for TasksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_under_pointer =
            window.is_window_active() && self.bounds.get().contains(&window.mouse_position());
        if !is_under_pointer {
            self.show_held();
        }
        self.has_ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        self.here = self.at_cursor().and_then(|at| self.lines[at].id().ok());
        let bounds = self.bounds.clone();
        let body = if self.lines.is_empty() {
            bounds.take();
            let has_failed = self.trouble.is_some() || self.unread.is_some();
            let nothing = self.nothing().map(|(title, text)| {
                let again = has_failed.then(|| self.again(cx).into_any_element());
                message("nothing", title, text, again.into_iter().collect())
            });
            // The keyboard can be here already when the first rows come.
            let place = div().size_full().track_focus(&self.focus);
            place.children(nothing).into_any_element()
        } else {
            let rows = uniform_list(
                "task-rows",
                self.lines.len(),
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.map(|at| this.draw_line(at, cx)).collect::<Vec<_>>()
                }),
            );
            div()
                .id("tasks")
                .role(Role::List)
                .aria_label(match &self.whose {
                    Whose::Mine => SharedString::from(self.tab.name()),
                    Whose::Of(_) => format!("Tasks of {}", self.subject()).into(),
                })
                .key_context(LIST)
                .test_support()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::on_key))
                // What was held back can come once the pointer is gone.
                .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                .on_prepaint(move |place, _, _| bounds.set(place))
                .size_full()
                .child(rows.size_full().track_scroll(&self.scroll))
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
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
            div()
                .id("news")
                .role(Role::Status)
                .aria_label("The list changed")
                .absolute()
                .bottom_2()
                .right_4()
                .px_2()
                .rounded_md()
                .bg(cx.roles().raised)
                .shadow(raised_shadow(cx))
                .child(show)
        });
        v_flex()
            .id("wiki-tasks")
            .relative()
            .size_full()
            .child(self.head(cx))
            .child(div().flex_1().min_h_0().child(body))
            // Over the rows, so nothing moves when it comes.
            .children(news)
            .children(notes_below(self.notes(cx), cx))
    }
}

fn choose_person(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let weak = cx.weak_entity();
    let me = shell.session().account.account_id.clone();
    let choose = move |it: Choice, window: &mut Window, cx: &mut App| {
        let screen = match it.id == me {
            true => WikiScreen::Tasks,
            false => WikiScreen::PersonTasks { id: it.id },
        };
        // This person doesn't have to be in the copy yet.
        let (id, called) = match &screen {
            WikiScreen::PersonTasks { id } => (id.clone(), it.name.to_string()),
            _ => (me.clone(), String::new()),
        };
        let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            if !called.is_empty() {
                let named = move |store: &mut Store| store.put_people(&[(id, called)]);
                shell.wiki.copy.write(named, cx).detach();
            }
            shell.go(Screen::Wiki(screen), window, cx);
        };
        with_shell(&weak, go, window, cx);
    };
    let people = owner::people(shell, "People", false, false, choose);
    pick::open("Whose tasks?", people, window, cx);
}

fn choose_space(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let (weak, copy) = (cx.weak_entity(), shell.wiki.copy.clone());
    let known = move |typed: &str, _: &App| {
        let Ok(all) = copy.read(Store::spaces) else {
            return Found {
                all: Vec::new(),
                note: Some("Jirst can't read its copy of Confluence".into()),
            };
        };
        let words = fold(typed);
        let mut all = all.unwrap_or_default();
        all.retain(|it| {
            let name = fold(&format!("{} {}", it.name, it.key));
            !it.archived && words.split_whitespace().all(|word| name.contains(word))
        });
        all.sort_by_cached_key(|it| fold(&it.name));
        let all = all.into_iter().map(|it| Choice {
            id: it.id.to_string(),
            name: it.name.into(),
            hint: Some(it.key.into()),
            look: Look::Icon(IconName::BookOpen),
            is_on: false,
        });
        Found {
            all: all.collect(),
            note: None,
        }
    };
    let source = Source {
        hint: "Search spaces",
        label: "Spaces".into(),
        known: Rc::new(known),
        ask: None,
        stays: false,
        choose: Rc::new(move |it, window, cx| {
            let screen = Screen::Wiki(WikiScreen::SpaceTasks { space: it.id });
            let go = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.go(screen, window, cx);
            };
            with_shell(&weak, go, window, cx);
        }),
    };
    pick::open("Tasks of which space?", source, window, cx);
}

impl Shell {
    /// Ticks an action item in the published text of a page, or takes that back. A message has
    /// "Undo". `false` when nothing changed, and then that was said too.
    pub(super) fn tick_task(
        &mut self,
        (page, local): TaskKey,
        done: bool,
        words: &str,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let act = move |store: &mut Store, now| plainly(store.tick_task(page, &local, done, now));
        let ticking = self.change_around(page, act, cx);
        let words = words.trim();
        let words = match words.char_indices().nth(SHORT) {
            Some((end, _)) => format!("{}…", words[..end].trim_end()),
            None => words.into(),
        };
        let said = match done {
            true => format!("Done: {words}"),
            false => format!("Not done any more: {words}"),
        };
        cx.spawn(async move |shell, cx| {
            let ticked = ticking.await;
            let is_done = ticked.is_ok();
            let _ = shell.update(cx, |shell, cx| match ticked {
                Ok(undo) => shell.say_changed(page, said, undo, cx),
                Err(why) => shell.say_not_changed(&why, cx),
            });
            is_done
        })
    }

    /// The list of tasks that is open.
    pub(crate) fn tasks_page(&self) -> Option<Entity<TasksPage>> {
        self.screens.view()?.downcast().ok()
    }

    pub(super) fn tell_tasks(&self, event: &WikiEvent, cx: &mut Context<Self>) {
        let open = self.tasks_page();
        for page in self.screens.all::<TasksPage>() {
            let is_shown = open.as_ref() == Some(&page);
            page.update(cx, |page, cx| page.hear(event, is_shown, cx));
        }
    }
}

/// Whose tasks to see, besides those of the page, which is an action of that page.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    if shell.screens.side() != Side::Confluence {
        return Vec::new();
    }
    type Run = fn(&mut Shell, &mut Window, &mut Context<Shell>);
    let mut all: Vec<(&str, IconName, Run)> = vec![
        ("Tasks of someone…", IconName::Users, choose_person),
        ("Tasks of a space…", IconName::BookOpen, choose_space),
    ];
    let tree = shell.wiki.tree.as_ref();
    if tree.is_some_and(|it| it.read(cx).space().is_some()) {
        all.push((
            "Tasks in this space",
            IconName::SquareCheck,
            |shell, window, cx| {
                let tree = shell.wiki.tree.as_ref();
                if let Some(space) = tree.and_then(|it| it.read(cx).space()) {
                    let space = space.to_string();
                    shell.go(Screen::Wiki(WikiScreen::SpaceTasks { space }), window, cx);
                }
            },
        ));
    }
    let all = all.into_iter().map(|(name, icon, run)| Command {
        name: name.into(),
        icon,
        keys: None,
        run,
    });
    all.collect()
}
