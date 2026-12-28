//! Everything in a space, or everything that a search found, in one list, to change several at once.
//! What can be done with the chosen ones is in `manage_bar.rs`.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use chrono::{DateTime, Utc, Weekday};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, Render, Role,
    ScrollStrategy, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    query::{Choice, Control, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER},
    store::StoreError,
    wiki::{
        Batch, Kind, Space, WikiEvent,
        find::{self, CHANGED, Filters, KIND, LABEL, PERSON, SPACE, Search, UNDER},
        manage::{self, Column, Line, Lines, Source, Wanted},
    },
};
use serde::{Deserialize, Serialize};

use super::{
    actions::{self, Target},
    copy::WikiCopy,
    drafts::untitled,
    finder::{Finder, FinderEvent},
    links::{How, look_of, with_shell},
    page::Where,
    pick::square,
    search_filters::{FromCopy, with_titles},
    space::{self, COPYING, GONE, message, top_row},
};
use crate::{
    fields::choice::Look as ChoiceLook,
    filter_bar::{FilterBar, FilterChanged, Offers},
    panel::{date_text, time_text},
    shell::{LocalCopy, Shell, thousands},
    shortcuts::{LIST, SELECTED},
    theme::{ActiveRoles, inner_ring},
    ui::{Hint, chosen as pressed, name, search_icon},
};

/// The columns and the order, in the copy of Jira, because "Copy again" throws that of Confluence
/// away.
const LOOK: &str = "app.wiki_manage";
const ROW: Pixels = px(32.);
/// The least that a title gets. Columns that don't fit next to it are left out.
const TITLE: Pixels = px(220.);
const TICK: Pixels = px(32.);
pub const STATUS: &str = "wiki-status";
pub const OWNER: &str = "wiki-owner";
const CREATED: &str = "created";
/// Confluence tells of at most this many people at once whether they are still there.
const PEOPLE: usize = 250;

const FIELDS: [(&str, &str, Control); 8] = [
    (KIND, "Type", Control::Choices),
    (STATUS, "Status", Control::Choices),
    (OWNER, "Owner", Control::People),
    (PERSON, "Contributor", Control::People),
    (CHANGED, "Last updated", Control::Period),
    (CREATED, "Created", Control::Period),
    (LABEL, "Label", Control::Choices),
    (UNDER, "Pages under", Control::Choices),
];

/// Not changed for this many days.
const QUIET: [(i64, &str); 5] = [
    (7, "7 days"),
    (30, "a month"),
    (91, "3 months"),
    (182, "6 months"),
    (365, "a year"),
];

/// What the list is of.
#[derive(Clone)]
pub enum Of {
    Space(u64),
    Search(Search),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    columns: Vec<Column>,
    /// The column, with `None` for the title, and whether it goes down. Without it: as the tree.
    sort: Option<(Option<Column>, bool)>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            columns: vec![
                Column::Kind,
                Column::Status,
                Column::Owner,
                Column::Changed,
                Column::Labels,
            ],
            sort: None,
        }
    }
}

fn width(column: Column) -> Pixels {
    px(match column {
        Column::Kind => 100.,
        Column::Status => 130.,
        Column::Owner | Column::ChangedBy | Column::Space => 140.,
        Column::Changed | Column::Created => 110.,
        Column::Labels => 180.,
        Column::Place => 200.,
        Column::Views => 72.,
    })
}

/// What Confluence says about a search that the copy can't answer by itself.
#[derive(Clone, Default)]
enum Asking {
    #[default]
    Nothing,
    Waiting,
    /// Whether these are all of them.
    Got(Vec<u64>, bool),
    Failed,
}

#[derive(Default)]
struct Question {
    cql: String,
    asking: Asking,
    _task: Option<Task<()>>,
}

impl Question {
    fn ids(&self) -> &[u64] {
        match &self.asking {
            Asking::Got(ids, _) => ids,
            _ => &[],
        }
    }
}

/// The lines that show, which are places in the same reading of them.
#[derive(Default)]
struct Shown {
    lines: Arc<Lines>,
    rows: Vec<usize>,
}

impl Shown {
    fn line(&self, row: usize) -> Option<&Line> {
        self.lines.all.get(*self.rows.get(row)?)
    }

    fn all(&self) -> impl Iterator<Item = &Line> {
        self.rows.iter().filter_map(|it| self.lines.all.get(*it))
    }

    fn place(&self, id: u64) -> Option<usize> {
        self.all().position(|it| it.id == id)
    }
}

struct Read {
    lines: Lines,
    space: Option<Space>,
    /// Confluence can have more that fit the search.
    asks: bool,
    /// The search found something that is no content.
    has_others: bool,
}

pub struct ManageView {
    of: Of,
    pub(super) shell: WeakEntity<Shell>,
    pub(super) copy: WikiCopy,
    jira: LocalCopy,
    finder: Entity<Finder>,
    space: Option<Space>,
    /// `None` until the copy was read.
    all: Option<Arc<Lines>>,
    has_failed: bool,
    has_others: bool,
    shown: Shown,
    /// For the lists of the filters.
    offered: Rc<RefCell<Arc<Lines>>>,
    among: Rc<RefCell<HashSet<u64>>>,
    pub(super) words: Entity<InputState>,
    bar: Entity<FilterBar>,
    fields: Vec<FieldFilter>,
    wanted: Wanted,
    look: Look,
    /// The search that this list is of, and the filters in it.
    found: Question,
    filtered: Question,
    /// Who of these people doesn't work here any more. The others weren't asked about yet.
    people: HashMap<String, bool>,
    asking_people: Option<Task<()>>,
    people_failed: bool,
    /// `None` when Confluence doesn't tell.
    views: HashMap<u64, Option<u64>>,
    viewing: Option<Task<()>>,
    pub(super) chosen: HashSet<u64>,
    cursor: usize,
    /// What that is about, so the keyboard stays with it when others come and go.
    at: Option<u64>,
    /// Where a range starts.
    from: Option<u64>,
    pub(super) batches: Vec<Batch>,
    pub(super) focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    width: Rc<Cell<Pixels>>,
    reading: Option<Task<()>>,
    reads_again: bool,
    arranging: Option<Task<()>>,
    _following: [Subscription; 5],
}

impl ManageView {
    pub fn new(
        of: Of,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<ManageView> {
        let this = cx.weak_entity();
        let (copy, jira) = (shell.wiki.copy.clone(), shell.copy.clone());
        let finder = shell.wiki.finder.clone();
        let look = jira.store.borrow().as_ref().and_then(|it| {
            let look = it.setting(LOOK).ok().flatten()?;
            serde_json::from_str::<Look>(&look).ok()
        });
        cx.new(|cx| {
            let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search titles"));
            let (offered, among) = (Rc::default(), Rc::default());
            let offers = FromLines {
                lines: Rc::clone(&offered),
                known: FromCopy {
                    finder: finder.clone(),
                    jira: jira.clone(),
                    archived: Rc::new(Cell::new(true)),
                    among: Some(Rc::clone(&among)),
                },
            };
            let focus = cx.focus_handle().tab_stop(true);
            let bar = cx.new(|cx| FilterBar::new(Rc::new(offers), false, cx.focus_handle()));
            let [blurs, focuses] =
                space::show_cursor_on_focus(&focus, window, cx, |this: &mut ManageView, cx| {
                    this.go_to(this.cursor, cx)
                });
            let following = [
                cx.subscribe(&words, |this: &mut ManageView, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.arrange(cx);
                    }
                }),
                cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    this.set_filter(filter.clone(), window, cx);
                }),
                cx.subscribe(&finder, |this, _, event, cx| match event {
                    FinderEvent::Gone(ids) => this.went(ids, cx),
                    FinderEvent::New | FinderEvent::Left(_) => this.read(cx),
                }),
                blurs,
                focuses,
            ];
            let mut view = ManageView {
                of,
                shell: this,
                copy,
                jira,
                finder: finder.clone(),
                space: None,
                all: None,
                has_failed: false,
                has_others: false,
                shown: Shown::default(),
                offered,
                among,
                words,
                bar,
                fields: Vec::new(),
                wanted: Wanted::default(),
                look: look.unwrap_or_default(),
                found: Question::default(),
                filtered: Question::default(),
                people: HashMap::new(),
                asking_people: None,
                people_failed: false,
                views: HashMap::new(),
                viewing: None,
                chosen: HashSet::new(),
                cursor: 0,
                at: None,
                from: None,
                batches: Vec::new(),
                focus,
                scroll: VirtualListScrollHandle::new(),
                width: Rc::default(),
                reading: None,
                reads_again: false,
                arranging: None,
                _following: following,
            };
            view.fill_bar(window, cx);
            view.read_batches();
            // It says when it has read everything, and that can be right now.
            cx.defer(move |cx| finder.update(cx, |it, cx| it.start(cx)));
            view.read(cx);
            view
        })
    }

    /// Someone comes back to it.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        // What couldn't be asked then can work now.
        self.views.retain(|_, it| it.is_some());
        self.people_failed = false;
        for it in [&mut self.found, &mut self.filtered] {
            if matches!(it.asking, Asking::Failed) {
                *it = Question::default();
            }
        }
        self.read_batches();
        self.read(cx);
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        // The rest comes through the finder, which reads everything again.
        if matches!(
            event,
            WikiEvent::Edits | WikiEvent::Tree(_) | WikiEvent::Changed(_)
        ) {
            self.read_batches();
            cx.notify();
        }
    }

    fn read_batches(&mut self) {
        // When it can't be read now, what was there stays.
        if let Ok(all) = self.copy.read(|store| store.batches()) {
            self.batches = all.unwrap_or_default();
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        let finder = self.finder.read(cx);
        let Some(known) = finder.known().cloned() else {
            self.has_failed = finder.has_failed;
            return cx.notify();
        };
        let (site, now) = (finder.site.clone(), finder.now());
        let (of, more) = (self.of.clone(), self.found.ids().to_vec());
        let read = move |store: &jirst_core::wiki::Store| {
            Ok(match of {
                Of::Space(id) => Read {
                    lines: Lines::read(store, &known, &site, &Source::Space(id))?,
                    space: store.space(id)?,
                    asks: false,
                    has_others: false,
                },
                Of::Search(search) => {
                    // Jirst can't read every query that Confluence can.
                    let found = find::advanced(store, &known, &search, &now)?;
                    let (hits, asks) = found.map_or((Vec::new(), true), |it| (it.hits, it.asks));
                    let (content, others): (Vec<_>, Vec<_>) =
                        hits.into_iter().partition(is_content);
                    let mut seen = HashSet::new();
                    let ids = content.into_iter().map(|it| it.id).chain(more);
                    let ids: Vec<u64> = ids.filter(|it| seen.insert(*it)).collect();
                    Read {
                        lines: Lines::read(store, &known, &site, &Source::These(&ids))?,
                        space: None,
                        asks,
                        has_others: !others.is_empty(),
                    }
                }
            })
        };
        let reading = self.copy.read_soon(read, cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.take(read, cx);
                if std::mem::take(&mut this.reads_again) {
                    this.read(cx);
                }
            });
        }));
    }

    fn take(&mut self, read: Result<Option<Read>, StoreError>, cx: &mut Context<Self>) {
        cx.notify();
        let Ok(Some(read)) = read else {
            // What shows stays.
            self.has_failed = true;
            return;
        };
        self.has_failed = false;
        (self.space, self.has_others) = (read.space, read.has_others);
        self.set_lines(Arc::new(read.lines), cx);
        if let Of::Search(search) = &self.of
            && read.asks
        {
            self.ask_site(search.clone(), true, cx);
        }
    }

    fn set_lines(&mut self, lines: Arc<Lines>, cx: &mut Context<Self>) {
        *self.offered.borrow_mut() = lines.clone();
        *self.among.borrow_mut() = lines.all.iter().map(|it| it.id).collect();
        self.all = Some(lines);
        self.ask_people(cx);
        self.arrange(cx);
    }

    /// Nobody may see these here any more, also not until the next reading.
    fn went(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        // What is on its way can still have them.
        self.reading = None;
        if let Some(all) = &self.all {
            let mut lines = (**all).clone();
            lines.forget(ids);
            let lines = Arc::new(lines);
            let left: HashMap<u64, usize> = (lines.all.iter().enumerate())
                .map(|(at, it)| (it.id, at))
                .collect();
            let rows = self.shown.all().filter_map(|it| left.get(&it.id).copied());
            let rows = rows.collect();
            self.put_rows(lines.clone(), rows, cx);
            self.set_lines(lines, cx);
        }
        self.read(cx);
    }

    // What shows.

    /// The filters that Confluence knows too.
    fn searched(&self, cx: &App) -> Option<Search> {
        let own = [STATUS, OWNER];
        let fields = self.fields.iter();
        let fields = fields.filter(|it| !own.contains(&&*it.field) && !it.test.is_empty());
        let mut fields: Vec<FieldFilter> = fields.cloned().collect();
        let words = self.words.read(cx).value().trim().to_string();
        if fields.is_empty() && words.is_empty() {
            return None;
        }
        if let Some(space) = &self.space {
            fields.push(FieldFilter {
                field: SPACE.into(),
                test: Test::Any(vec![Some(Choice {
                    name: space.name.clone(),
                    ids: vec![space.key.clone()],
                })]),
            });
        }
        Some(Search::Filters(Filters {
            words,
            titles_only: true,
            archived: true,
            fields,
            ..Filters::default()
        }))
    }

    /// Works out what shows and in which order, away from the screen.
    pub(super) fn arrange(&mut self, cx: &mut Context<Self>) {
        let finder = self.finder.read(cx);
        let (Some(lines), Some(known)) = (self.all.clone(), finder.known().cloned()) else {
            return;
        };
        let (now, search) = (finder.now(), self.searched(cx));
        let cql = search.as_ref().map(Search::cql).unwrap_or_default();
        if self.filtered.cql != cql {
            self.filtered = Question::default();
        }
        let more = self.filtered.ids().to_vec();
        let test = |field: &str| {
            let it = self.fields.iter().find(|it| it.field == field);
            it.map(|it| it.test.clone())
        };
        let wanted = Wanted {
            status: test(STATUS),
            owner: test(OWNER),
            ..self.wanted.clone()
        };
        let left = self.people.iter().filter(|it| *it.1);
        let left: HashSet<String> = left.map(|it| it.0.clone()).collect();
        let (sort, asked) = (self.look.sort, search.clone());
        let work = move |store: &jirst_core::wiki::Store| {
            let (fits, asks) = match &search {
                None => (None, false),
                Some(search) => {
                    let found = find::advanced(store, &known, search, &now)?;
                    let (hits, asks) = found.map_or((Vec::new(), true), |it| (it.hits, it.asks));
                    let hits = hits.into_iter().filter(is_content).map(|it| it.id);
                    (Some(hits.chain(more).collect::<HashSet<u64>>()), asks)
                }
            };
            let places: HashMap<u64, usize> = (lines.all.iter().enumerate())
                .map(|(at, it)| (it.id, at))
                .collect();
            let all = lines.all.iter();
            let all = all.filter(|it| fits.as_ref().is_none_or(|fits| fits.contains(&it.id)));
            let mut all: Vec<&Line> = all
                .filter(|it| wanted.fits(it, &lines, &left, &now.me, now.at))
                .collect();
            if let Some((by, down)) = sort {
                manage::sort(&mut all, by, down);
            }
            let rows: Vec<usize> = all.iter().map(|it| places[&it.id]).collect();
            Ok((lines.clone(), rows, asks))
        };
        let working = self.copy.read_soon(work, cx);
        // An older one that is still busy is dropped here.
        self.arranging = Some(cx.spawn(async move |this, cx| {
            let done = working.await;
            let _ = this.update(cx, |this, cx| {
                this.arranging = None;
                let Ok(Some((lines, rows, asks))) = done else {
                    this.has_failed = true;
                    return cx.notify();
                };
                this.put_rows(lines, rows, cx);
                if let Some(search) = asked.filter(|_| asks) {
                    this.ask_site(search, false, cx);
                }
            });
        }));
        cx.notify();
    }

    fn put_rows(&mut self, lines: Arc<Lines>, rows: Vec<usize>, cx: &mut Context<Self>) {
        self.shown = Shown { lines, rows };
        // Nobody can see that something is chosen that doesn't show, so it isn't.
        if !self.chosen.is_empty() {
            let there: HashSet<u64> = self.shown.all().map(|it| it.id).collect();
            self.chosen.retain(|it| there.contains(it));
        }
        let last = self.shown.rows.len().saturating_sub(1);
        let place = self.at.and_then(|id| self.shown.place(id));
        self.cursor = place.unwrap_or(self.cursor.min(last));
        self.at = self.shown.line(self.cursor).map(|it| it.id);
        cx.notify();
    }

    /// Asks Confluence what else fits: for the whole list, or for its filters.
    fn ask_site(&mut self, search: Search, is_whole: bool, cx: &mut Context<Self>) {
        let cql = search.cql();
        let question = match is_whole {
            true => &self.found,
            false => &self.filtered,
        };
        if question.cql == cql && !matches!(question.asking, Asking::Nothing) {
            return;
        }
        let ask = self.shell.clone();
        let task = cx.spawn(async move |this, cx| {
            // After the main window did what it is busy with.
            let ask = ask.read_with(cx, |shell, _| shell.ask_around());
            let answer = match ask {
                Ok(Some(ask)) => {
                    let asking = cx.background_spawn(async move { ask.found(&search) });
                    asking.await.ok()
                }
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                let asking = match answer {
                    Some((ids, is_all)) => Asking::Got(ids, is_all),
                    None => Asking::Failed,
                };
                let is_new = matches!(&asking, Asking::Got(ids, _) if !ids.is_empty());
                match is_whole {
                    true => this.found.asking = asking,
                    false => this.filtered.asking = asking,
                }
                match (is_new, is_whole) {
                    (false, _) => cx.notify(),
                    (true, true) => this.read(cx),
                    (true, false) => this.arrange(cx),
                }
            });
        });
        let question = Question {
            cql,
            asking: Asking::Waiting,
            _task: Some(task),
        };
        match is_whole {
            true => self.found = question,
            false => self.filtered = question,
        }
        cx.notify();
    }

    /// Asks which owners left, once someone wants to know.
    fn ask_people(&mut self, cx: &mut Context<Self>) {
        if !self.wanted.without_owner || self.asking_people.is_some() || self.people_failed {
            return;
        }
        let Some(all) = &self.all else { return };
        let owners = all.all.iter().filter_map(|it| it.owner.clone());
        let mut new: Vec<String> = owners.filter(|it| !self.people.contains_key(it)).collect();
        new.sort();
        new.dedup();
        if new.is_empty() {
            return;
        }
        new.truncate(PEOPLE);
        let shell = self.shell.clone();
        self.asking_people = Some(cx.spawn(async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_around());
            let asked = new.clone();
            let answer = match ask {
                Ok(Some(ask)) => {
                    let asking = cx.background_spawn(async move { ask.left(&asked) });
                    asking.await.ok()
                }
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.asking_people = None;
                match answer {
                    Some(left) => {
                        let all = new.into_iter().map(|it| (left.contains(&it), it));
                        this.people.extend(all.map(|(left, it)| (it, left)));
                        // The rest of them.
                        this.ask_people(cx);
                        this.arrange(cx);
                    }
                    None => this.people_failed = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Asks how often these were looked at, one after the other.
    fn want_views(&mut self, rows: &Range<usize>, cx: &mut Context<Self>) {
        if self.viewing.is_some() || !self.look.columns.contains(&Column::Views) {
            return;
        }
        let ids = rows.clone().filter_map(|it| self.shown.line(it));
        // Confluence only counts for these.
        let ids = ids.filter(|it| matches!(it.kind, Kind::Page | Kind::Blog));
        let ids = ids.map(|it| it.id);
        let next = ids.into_iter().find(|it| !self.views.contains_key(it));
        let Some(id) = next else { return };
        let shell = self.shell.clone();
        self.viewing = Some(cx.spawn(async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_around());
            let views = match ask {
                Ok(Some(ask)) => {
                    let asking = cx.background_spawn(async move { ask.views(id) });
                    asking.await.ok()
                }
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.viewing = None;
                this.views.insert(id, views);
                // Drawing asks for the next one.
                cx.notify();
            });
        }));
    }

    // What someone does.

    fn fill_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let always = FIELDS.iter().map(|it| it.0.to_string()).collect();
        if let Some(known) = self.finder.read(cx).known() {
            let mut filters = Filters {
                fields: std::mem::take(&mut self.fields),
                ..Filters::default()
            };
            with_titles(&mut filters, known);
            self.fields = filters.fields;
        }
        let fields = self.fields.clone();
        self.bar
            .update(cx, |bar, cx| bar.show(always, fields, window, cx));
        cx.notify();
    }

    fn set_filter(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.retain(|it| it.field != filter.field);
        if !filter.test.is_empty() {
            self.fields.push(filter);
        }
        self.fill_bar(window, cx);
        self.arrange(cx);
    }

    fn want(&mut self, change: impl FnOnce(&mut Wanted), cx: &mut Context<Self>) {
        change(&mut self.wanted);
        self.people_failed = false;
        self.ask_people(cx);
        self.arrange(cx);
    }

    fn has_filters(&self, cx: &App) -> bool {
        !self.fields.is_empty()
            || !self.wanted.is_empty()
            || !self.words.read(cx).value().trim().is_empty()
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.clear();
        self.wanted = Wanted::default();
        self.bar.update(cx, |bar, cx| drop(bar.close(cx)));
        self.words
            .update(cx, |words, cx| words.set_value("", window, cx));
        self.fill_bar(window, cx);
        // The button is gone.
        self.focus.focus(window, cx);
        self.arrange(cx);
    }

    fn keep_look(&mut self, cx: &mut Context<Self>) {
        if let Ok(look) = serde_json::to_string(&self.look)
            && let Some(store) = self.jira.store.borrow_mut().as_mut()
        {
            // Without it, only the next start is different.
            let _ = store.set_setting(LOOK, &look);
        }
        cx.notify();
    }

    fn turn_column(&mut self, column: Column, cx: &mut Context<Self>) {
        let on = !self.look.columns.contains(&column);
        // In their own order, whichever someone chose first.
        let all = Column::ALL.into_iter();
        let columns = all.filter(|it| match *it == column {
            true => on,
            false => self.look.columns.contains(it),
        });
        self.look.columns = columns.collect();
        self.keep_look(cx);
    }

    fn sort_by(&mut self, sort: Option<(Option<Column>, bool)>, cx: &mut Context<Self>) {
        self.look.sort = sort;
        self.keep_look(cx);
        self.arrange(cx);
    }

    /// Up, down, and back to the order of the tree.
    fn press_header(&mut self, column: Option<Column>, cx: &mut Context<Self>) {
        let next = match self.look.sort {
            Some((by, false)) if by == column => Some((column, true)),
            Some((by, true)) if by == column => None,
            _ => Some((column, false)),
        };
        self.sort_by(next, cx);
    }

    pub(super) fn go_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let last = self.shown.rows.len().saturating_sub(1);
        self.cursor = row.min(last);
        self.at = self.shown.line(self.cursor).map(|it| it.id);
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Those that show of this one and what is below it.
    fn with_below(&self, id: u64) -> Vec<u64> {
        let below = self.shown.lines.with_below(id);
        let all = self.shown.all().map(|it| it.id);
        all.filter(|it| below.contains(it)).collect()
    }

    /// Turns this one on or off, with everything below it or alone.
    fn turn(&mut self, id: u64, with_below: bool, cx: &mut Context<Self>) {
        let ids: HashSet<u64> = match with_below {
            true => self.with_below(id).into_iter().collect(),
            false => HashSet::from([id]),
        };
        match self.chosen.contains(&id) {
            true => self.chosen.retain(|it| !ids.contains(it)),
            false => self.chosen.extend(ids),
        }
        self.from = Some(id);
        cx.notify();
    }

    /// Chooses everything from where the last choice was up to this row.
    fn choose_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let from = self.from.and_then(|id| self.shown.place(id));
        let from = from.unwrap_or(self.cursor);
        self.from = self.shown.line(from).map(|it| it.id);
        let last = self.shown.rows.len();
        let rows = from.min(row)..(from.max(row) + 1).min(last);
        let ids = rows.filter_map(|it| Some(self.shown.line(it)?.id));
        let ids: Vec<u64> = ids.collect();
        self.chosen.extend(ids);
        self.go_to(row, cx);
    }

    fn choose_all(&mut self, cx: &mut Context<Self>) {
        self.chosen = self.shown.all().map(|it| it.id).collect();
        cx.notify();
    }

    pub(super) fn choose_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen.clear();
        self.from = None;
        // The button for it can be what had the keyboard.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The box, and a click next to the title with a key held.
    fn press(&mut self, id: u64, keys: Modifiers, cx: &mut Context<Self>) {
        let Some(row) = self.shown.place(id) else {
            return;
        };
        if keys.shift {
            return self.choose_to(row, cx);
        }
        self.go_to(row, cx);
        self.turn(id, !(keys.secondary(cx) || keys.alt), cx);
    }

    fn open(&mut self, id: u64, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_content(id, None, how, Where::Main, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let Some(id) = self.shown.line(self.cursor).map(|it| it.id) else {
            return;
        };
        let is_plain = !(held.control || held.alt || held.platform);
        let (at, last) = (self.cursor, self.shown.rows.len() - 1);
        let page = (self.scroll.bounds().size.height / ROW).floor().max(2.) as usize - 1;
        let to = match key {
            "up" => Some(at.saturating_sub(1)),
            "down" => Some((at + 1).min(last)),
            "home" => Some(0),
            "end" => Some(last),
            "pageup" => Some(at.saturating_sub(page)),
            "pagedown" => Some((at + page).min(last)),
            _ => None,
        };
        match (key, to) {
            (_, Some(to)) if is_plain && held.shift => self.choose_to(to, cx),
            (_, Some(to)) if is_plain => self.go_to(to, cx),
            ("space", _) if !held.shift => self.turn(id, is_plain, cx),
            ("a", _) if held.secondary(cx) && !held.shift && !held.alt => self.choose_all(cx),
            ("escape", _) if is_plain && !self.chosen.is_empty() => self.choose_none(window, cx),
            ("enter", _) => self.open(id, How::of(held, cx), window, cx),
            ("f10", _) if held.shift && is_plain => self.open_menu_with_key(window, cx),
            ("menu", _) if is_plain => self.open_menu_with_key(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_menu_with_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.scroll.bounds();
        // The menu needs the place of the row now, and not after the next frame.
        let top = ROW * self.cursor as f32;
        let lowest = (list.size.height - top - ROW).min(px(0.));
        let y = self.scroll.offset().y.max(-top).min(lowest.max(-top));
        self.scroll.set_offset(point(px(0.), y));
        let at = point(list.left() + TICK, list.top() + y + top + ROW);
        self.open_menu(self.cursor, at, window, cx);
    }

    /// Of one of the chosen ones it is about all of them.
    fn open_menu(
        &mut self,
        row: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.shown.line(row).map(|it| it.id) else {
            return;
        };
        self.go_to(row, cx);
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        let is_of_all = self.chosen.len() > 1 && self.chosen.contains(&id);
        let below = self.with_below(id).len() - 1;
        let target = self.copy.read(|store| Target::read(store, id));
        let target = target.ok().flatten().flatten();
        let (this, shell) = (cx.weak_entity(), self.shell.clone());
        let is_offline = shell.read_with(cx, |shell, _| shell.is_offline());
        let is_offline = is_offline.unwrap_or(true);
        let count = self.chosen.len();
        let label = match is_of_all {
            true => format!("Actions for {}", items(count)),
            false => "Actions for this item".into(),
        };
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label(label).min_w(px(180.));
            if is_of_all {
                return Self::menu_of_all(menu, count, &this);
            }
            let choose = |name: SharedString, with_below: bool| {
                let this = this.clone();
                PopupMenuItem::new(name).on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.chosen.remove(&id);
                        this.turn(id, with_below, cx);
                    });
                })
            };
            let menu = match below {
                0 => menu.item(choose("Select".into(), false)),
                below => menu
                    .item(choose(format!("Select with {below} below").into(), true))
                    .item(choose("Select only this".into(), false)),
            };
            match &target {
                Some(target) => actions::items(menu.separator(), target, is_offline, &shell),
                None => menu,
            }
        });
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_menu_at(at, menu, window, cx);
        };
        with_shell(&self.shell, open, window, cx);
    }

    /// The columns that fit next to the title.
    fn columns(&self) -> Vec<Column> {
        let mut room = self.width.get() - TICK - TITLE - px(24.);
        let all = self.look.columns.iter().copied();
        all.take_while(|it| {
            room -= width(*it);
            room >= px(0.)
        })
        .collect()
    }

    /// What `manage_bar.rs` writes in a file.
    pub(super) fn table(&self) -> (Arc<Lines>, Vec<usize>, Vec<Column>, HashMap<u64, u64>) {
        let views = self.views.iter();
        let views = views.filter_map(|(id, it)| Some((*id, (*it)?)));
        (
            self.shown.lines.clone(),
            self.shown.rows.clone(),
            self.look.columns.clone(),
            views.collect(),
        )
    }

    /// The chosen ones, from top to bottom.
    pub(super) fn chosen_ids(&self) -> Vec<u64> {
        let all = self.shown.all().map(|it| it.id);
        all.filter(|it| self.chosen.contains(it)).collect()
    }

    /// What this list is called in the name of a file.
    pub(super) fn title(&self) -> String {
        match (&self.of, &self.space) {
            (Of::Search(_), _) => "Search results".into(),
            (Of::Space(_), Some(space)) => space.name.clone(),
            (Of::Space(_), None) => "Content".into(),
        }
    }

    pub(super) fn zone(&self, cx: &App) -> chrono_tz::Tz {
        self.finder.read(cx).now().zone
    }

    pub fn focus(&self) -> Option<FocusHandle> {
        (!self.shown.rows.is_empty()).then(|| self.focus.clone())
    }

    #[cfg(test)]
    pub fn ids(&self) -> Vec<u64> {
        self.shown.all().map(|it| it.id).collect()
    }

    #[cfg(test)]
    pub fn wanted_people_failed(&self) -> bool {
        self.wanted.without_owner && self.people_failed
    }

    #[cfg(test)]
    pub fn cursor(&self) -> Option<u64> {
        self.at
    }

    // How it looks.

    /// What is missing in the list, or can be wrong in it.
    fn notes(&self, cx: &App) -> Vec<&'static str> {
        let mut notes = Vec::new();
        let Some(all) = &self.all else { return notes };
        if self.has_failed {
            notes.push("Not updated: Jirst can't read its copy");
        }
        if !all.is_whole {
            notes.push("Still copying, so more can come");
        }
        let has = |field: &str| self.fields.iter().any(|it| it.field == field);
        if !all.has_labels && (has(LABEL) || has(STATUS)) {
            notes.push("Jirst doesn't know every label and status yet, so more can come");
        }
        if self.wanted.unlinked && !all.knows_links {
            notes.push("Jirst doesn't know every link yet, so something can link to these");
        }
        if self.wanted.without_owner {
            if self.asking_people.is_some() {
                notes.push("Asking Confluence who left…");
            } else if self.people_failed {
                notes.push("Confluence didn't say who left, so there can be more");
            }
        }
        for it in [&self.found, &self.filtered] {
            match it.asking {
                Asking::Waiting => notes.push("Asking Confluence for more…"),
                Asking::Failed => notes.push("Confluence didn't answer, so there can be more"),
                Asking::Got(_, false) => notes.push("Confluence has more than Jirst asks for"),
                Asking::Got(_, true) | Asking::Nothing => {}
            }
        }
        if self.has_others {
            notes.push("Files, comments and spaces aren't in this list");
        }
        if self.finder.read(cx).is_reading() {
            notes.push("Reading…");
        }
        notes
    }

    fn count(&self, cx: &App) -> String {
        let all = self.all.as_ref().map_or(0, |it| it.all.len());
        let some = self.shown.rows.len();
        let number = |count: usize| thousands(count as u64);
        match self.has_filters(cx) {
            true => format!("{} of {}", number(some), items(all)),
            false => items(some),
        }
    }

    fn quiet_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (now, this) = (self.wanted.quiet, cx.weak_entity());
        let name = QUIET.iter().find(|it| Some(it.0) == now).map(|it| it.1);
        let label = match name {
            Some(name) => format!("Not changed for {name}"),
            None => "Not changed for".into(),
        };
        pressed(Button::new("quiet-for"), now.is_some(), cx)
            .ghost()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let item = |days: Option<i64>, name: &'static str| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(name).checked(days == now);
                    item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.want(|it| it.quiet = days, cx));
                    })
                };
                let menu = menu.item(item(None, "Any time"));
                let all = QUIET.iter();
                all.fold(menu, |menu, (days, name)| {
                    menu.item(item(Some(*days), name))
                })
            })
    }

    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        type Set = fn(&mut Wanted, bool);
        let check = |id: &'static str, label: &'static str, on: bool, set: Set| {
            let this = cx.weak_entity();
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_change(move |on, _, cx| {
                    let on = *on;
                    let _ = this.update(cx, |this, cx| this.want(|it| set(it, on), cx));
                })
        };
        let left = check(
            "owner-left",
            "Owner left",
            self.wanted.without_owner,
            |it, on| it.without_owner = on,
        );
        let unlinked = check(
            "unlinked",
            "Nothing links to it",
            self.wanted.unlinked,
            |it, on| it.unlinked = on,
        );
        let words = Input::new(&self.words)
            .small()
            .cleanable(true)
            .aria_label("Search titles")
            .prefix(search_icon(cx));
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_3()
            .py_2()
            .gap_x_3()
            .gap_y_1()
            .text_sm()
            .child(div().w(px(200.)).child(words))
            .child(div().min_w_0().child(self.bar.clone()))
            .child(self.quiet_button(cx))
            .child(left)
            .child(unlinked)
    }

    /// The order and the columns, for the keyboard too. The names above the columns are for the
    /// pointer.
    fn order_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (now, this) = (self.look.sort, cx.weak_entity());
        let is_space = matches!(self.of, Of::Space(_));
        let own = if is_space { "Tree" } else { "As found" };
        let name = now.map_or(own, |it| it.0.map_or("Title", Column::name));
        Button::new("manage-order")
            .ghost()
            .small()
            .label(name)
            .dropdown_caret(true)
            .accessibility_label(format!("Sort by: {name}"))
            .dropdown_menu(move |menu, _, _| {
                let item = |name: &'static str, to: Option<(Option<Column>, bool)>| {
                    let this = this.clone();
                    let is_on = to.map(|it| it.0) == now.map(|it| it.0);
                    let item = PopupMenuItem::new(name).checked(is_on);
                    item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.sort_by(to, cx));
                    })
                };
                let menu = menu.item(item(own, None));
                let menu = menu.item(item("Title", Some((None, false))));
                let menu = sortable().fold(menu, |menu, it| {
                    menu.item(item(it.name(), Some((Some(it), false))))
                });
                let Some((by, down)) = now else { return menu };
                let turn = this.clone();
                let turned = PopupMenuItem::new("Turn the order around").checked(down);
                menu.separator().item(turned.on_click(move |_, _, cx| {
                    let _ = turn.update(cx, |this, cx| this.sort_by(Some((by, !down)), cx));
                }))
            })
    }

    fn columns_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (now, this) = (self.look.columns.clone(), cx.weak_entity());
        Button::new("manage-columns")
            .ghost()
            .small()
            .icon(IconName::Columns2)
            .accessibility_label("Columns")
            .hint("Columns")
            .dropdown_menu(move |menu, _, _| {
                Column::ALL.into_iter().fold(menu, |menu, it| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(it.name()).checked(now.contains(&it));
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.turn_column(it, cx));
                    }))
                })
            })
    }

    /// The count, or what to do with the chosen ones. It keeps its height.
    fn line_above(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let line = h_flex()
            .flex_shrink_0()
            .h_10()
            .px_3()
            .gap_2()
            .text_sm()
            .border_b_1()
            .border_color(roles.line);
        if !self.chosen.is_empty() {
            return line.bg(roles.selected).child(self.selection(cx));
        }
        let notes = self.notes(cx).join(". ");
        let clear = self.has_filters(cx).then(|| {
            let clear = Button::new("clear-filters").ghost().small();
            let clear = clear.label("Clear filters").flex_shrink_0();
            clear.on_click(cx.listener(|this, _, window, cx| this.clear_filters(window, cx)))
        });
        let count = div().flex_shrink_0().child(self.count(cx));
        line.child(count)
            .children(clear)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(name("manage-note", notes)),
            )
            .child(self.order_button(cx))
            .child(self.columns_button(cx))
            .child(self.export_button(cx))
    }

    fn header(&self, columns: &[Column], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sort = self.look.sort;
        let cell = |column: Option<Column>, cx: &mut Context<Self>| {
            let label = column.map_or("Title", Column::name);
            let arrow = sort.filter(|it| it.0 == column).map(|(_, down)| {
                let icon = match down {
                    true => IconName::ArrowDown,
                    false => IconName::ArrowUp,
                };
                Icon::new(icon).xsmall().text_color(cx.roles().accent_text)
            });
            let cell = h_flex()
                .id(SharedString::from(format!("sort-{label}")))
                .gap_1()
                .px_1()
                .child(label)
                .children(arrow);
            match column == Some(Column::Views) {
                // Jirst knows them only of what was on the screen.
                true => cell,
                false => cell
                    .cursor_pointer()
                    .hover(|it| it.text_color(cx.roles().text))
                    .on_click(cx.listener(move |this, _, _, cx| this.press_header(column, cx))),
            }
        };
        let (count, some) = (self.shown.rows.len(), self.chosen.len());
        let tick = Checkbox::new("choose-all")
            .checked(count > 0 && some == count)
            .indeterminate(some > 0 && some < count)
            .tab_stop(false)
            .accessibility_label(match some {
                0 => format!("Select all {}", items(count)),
                _ => "Clear selection".into(),
            })
            .on_change(
                cx.listener(|this, _: &bool, window, cx| match this.chosen.is_empty() {
                    true => this.choose_all(cx),
                    false => this.choose_none(window, cx),
                }),
            );
        let title = cell(None, cx).flex_1().min_w_0();
        let columns: Vec<_> = columns
            .iter()
            .map(|it| cell(Some(*it), cx).w(width(*it)).flex_shrink_0())
            .collect();
        h_flex()
            .flex_shrink_0()
            .h_7()
            .px_3()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .border_b_1()
            .border_color(cx.roles().line)
            .child(h_flex().w(TICK).flex_shrink_0().child(tick))
            .child(title)
            .children(columns)
    }

    /// What a line says in a column.
    fn text(&self, it: &Line, column: Column) -> SharedString {
        let date = |at: Option<DateTime<Utc>>| at.map_or(String::new(), date_text);
        let not_known = "Not known yet";
        match column {
            Column::Kind => look_of(it.kind, it.live).1.into(),
            Column::Status | Column::Labels if !it.is_known => not_known.into(),
            Column::Status => it
                .status
                .as_ref()
                .map_or("".into(), |it| SharedString::from(it.name.clone())),
            Column::Labels => it.labels.join(", ").into(),
            Column::Owner => {
                let has_left = it.owner.as_ref().and_then(|it| self.people.get(it));
                let name = person(&it.owner, &it.owner_name);
                match has_left {
                    Some(true) => format!("{name} (left)").into(),
                    _ => name.into(),
                }
            }
            Column::ChangedBy => it.changed_by.clone().unwrap_or_default().into(),
            Column::Changed => date(it.changed).into(),
            Column::Created => date(it.made).into(),
            Column::Place => it.place.clone().into(),
            Column::Space => it.in_space.clone().into(),
            Column::Views => match self.views.get(&it.id) {
                Some(Some(views)) => thousands(*views).into(),
                Some(None) => "?".into(),
                None if matches!(it.kind, Kind::Page | Kind::Blog) => "…".into(),
                None => "".into(),
            },
        }
    }

    fn row(
        &self,
        row: usize,
        columns: &[Column],
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let it = self.shown.line(row)?;
        let roles = cx.roles();
        let (id, title) = (it.id, untitled(&it.title));
        let is_on = self.chosen.contains(&id);
        let has_ring = has_keyboard && row == self.cursor;
        let mut label = format!("{title}, {}", look_of(it.kind, it.live).1);
        let cells: Vec<AnyElement> = columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let text = self.text(it, *column);
                if *column != Column::Kind && !text.is_empty() {
                    label += &format!(", {}: {text}", column.name());
                }
                let colour = (it.status.as_ref()).filter(|_| *column == Column::Status);
                let colour = colour.map(|it| square(&it.colour, cx));
                let exact = match column {
                    Column::Changed => it.changed,
                    Column::Created => it.made,
                    _ => None,
                };
                let text = match exact {
                    Some(at) => text_with(("cell-time", id), text, time_text(at)),
                    None => name("cell", text),
                };
                h_flex()
                    .id(("cell", at))
                    .w(width(*column))
                    .flex_shrink_0()
                    .px_1()
                    .gap_1()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .children(colour)
                    .child(text)
                    .into_any_element()
            })
            .collect();
        let tick = Checkbox::new(("choose", id))
            .checked(is_on)
            .tab_stop(false)
            .accessibility_label(format!("Select {title}"))
            .on_change(cx.listener(move |this, _: &bool, window, cx| {
                this.focus.focus(window, cx);
                this.press(id, window.modifiers(), cx);
            }));
        // In another order a place in the tree says nothing.
        let level = self.look.sort.map_or(it.level, |_| 0).min(12);
        let icon = look_of(it.kind, it.live).0;
        let line = h_flex()
            .size_full()
            .px_3()
            .when(is_on, |line| line.bg(roles.selected))
            .when(!is_on, |line| line.hover(|line| line.bg(roles.hover)))
            .when(has_ring, |line| {
                line.shadow(vec![inner_ring(roles.accent_text, 2.)])
            })
            .child(h_flex().w(TICK).flex_shrink_0().child(tick))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .gap_2()
                    .pl(px(4. + 14. * level as f32))
                    .child(Icon::new(icon).small().text_color(roles.text_muted))
                    .child(
                        div()
                            .id("open")
                            .min_w_0()
                            .cursor_pointer()
                            .hover(|it| it.underline())
                            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                                let keys = click.modifiers();
                                // With Shift it is about choosing, as in the rest of the row.
                                if keys.shift || click.click_count() > 1 {
                                    return;
                                }
                                cx.stop_propagation();
                                this.focus.focus(window, cx);
                                if let Some(row) = this.shown.place(id) {
                                    this.go_to(row, cx);
                                }
                                this.open(id, How::of(keys, cx), window, cx);
                            }))
                            .child(name("title", title)),
                    ),
            )
            .children(cells);
        let row = div()
            .id(("manage-row", id))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(is_on)
            .aria_position_in_set(row)
            .when(has_ring, |it| it.aria_active_descendant())
            .test_support()
            .w_full()
            .h(ROW)
            .text_sm()
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                let keys = click.modifiers();
                if keys.shift || keys.secondary(cx) || keys.alt {
                    return this.press(id, keys, cx);
                }
                if let Some(row) = this.shown.place(id) {
                    this.go_to(row, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    if let Some(row) = this.shown.place(id) {
                        this.open_menu(row, press.position, window, cx);
                    }
                }),
            )
            .child(line);
        Some(row.into_any_element())
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_space = matches!(self.of, Of::Space(_));
        let (title, text) = match () {
            () if self.has_failed => ("Jirst can't read its copy", "It is still in Confluence."),
            () if self.all.is_none() => ("Reading…", "This takes a moment."),
            () if self.has_filters(cx) => (
                "Nothing fits these filters",
                "Take one away to see more of what is here.",
            ),
            () if self.all.as_ref().is_some_and(|it| !it.is_whole) => ("Nothing so far", COPYING),
            () if is_space && self.space.is_none() => GONE,
            () if is_space => ("Nothing here yet", "Pages of this space show up here."),
            () => ("Nothing found", "Try another search."),
        };
        let clear = (self.has_filters(cx) && !self.has_failed && self.all.is_some()).then(|| {
            let clear = Button::new("clear-all-filters").label("Clear filters");
            let clear =
                clear.on_click(cx.listener(|this, _, window, cx| this.clear_filters(window, cx)));
            clear.into_any_element()
        });
        let again = self.has_failed.then(|| {
            let again = Button::new("read-again").label("Try again");
            let again = again.on_click(cx.listener(|this, _, _, cx| {
                let finder = this.finder.clone();
                cx.defer(move |cx| finder.update(cx, |it, cx| it.start(cx)));
                this.read(cx);
            }));
            again.into_any_element()
        });
        let acts = clear.into_iter().chain(again).collect();
        message("manage-nothing", title, text, acts)
    }

    fn top(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let of = match (&self.of, &self.space) {
            (Of::Search(_), _) => "Search results".to_string(),
            (_, space) => space.as_ref().map_or(String::new(), |it| it.name.clone()),
        };
        let title = div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD);
        let of = div().min_w_0().text_sm().child(name("manage-of", of));
        top_row(cx)
            .gap_2()
            .child(title.child("Manage content"))
            .child(of.text_color(cx.roles().text_muted))
    }
}

/// Files, comments and spaces can be found too, but nothing of this list is for them.
fn is_content(it: &jirst_core::wiki::cql::Hit) -> bool {
    use jirst_core::wiki::cql::What;
    !matches!(it.what, What::File | What::Comment | What::Space)
}

fn person(id: &Option<String>, name: &Option<String>) -> String {
    match (id, name) {
        (_, Some(name)) => name.clone(),
        (Some(_), None) => "Someone".into(),
        (None, None) => String::new(),
    }
}

/// Text with more of it in a tooltip.
fn text_with(id: (&'static str, u64), text: SharedString, more: String) -> AnyElement {
    use gpui_kit::component::tooltip::Tooltip;
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .child(text)
        .tooltip(move |window, cx| Tooltip::new(more.clone()).build(window, cx))
        .into_any_element()
}

pub(super) fn items(count: usize) -> String {
    match count {
        1 => "1 item".into(),
        count => format!("{} items", thousands(count as u64)),
    }
}

fn sortable() -> impl Iterator<Item = Column> {
    // Jirst knows the views only of what was on the screen.
    Column::ALL.into_iter().filter(|it| *it != Column::Views)
}

impl Render for ManageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let all = v_flex()
            .size_full()
            .relative()
            .on_prepaint(move |bounds, window, _| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    // Which columns fit depends on it.
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .child(self.heard())
            .child(self.top(cx));
        if self.all.is_none() {
            return all.child(div().flex_1().min_h_0().child(self.nothing(cx)));
        }
        let all = all
            .child(self.filters(cx))
            .child(self.line_above(cx))
            .children(self.progress(cx));
        let count = self.shown.rows.len();
        if count == 0 {
            return all.child(div().flex_1().min_h_0().child(self.nothing(cx)));
        }
        let columns = self.columns();
        let header = self.header(&columns, cx);
        let sizes = Rc::new(vec![size(px(0.), ROW); count]);
        let list = v_virtual_list(
            cx.entity(),
            "manage-rows",
            sizes,
            move |this, range: Range<usize>, window, cx| {
                this.want_views(&range, cx);
                let has_keyboard =
                    this.focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .filter_map(|row| this.row(row, &columns, has_keyboard, cx))
                    .collect::<Vec<_>>()
            },
        );
        let list = div()
            .id("manage")
            .role(Role::ListBox)
            .aria_label(format!("Content of {}", self.title()))
            .aria_size_of_set(count)
            .key_context(&*match self.chosen.is_empty() {
                true => LIST.to_string(),
                false => format!("{LIST} {SELECTED}"),
            })
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .min_h_0()
            .bg(cx.roles().page)
            .child(list.size_full().track_scroll(&self.scroll))
            .vertical_scrollbar(&self.scroll);
        all.child(header).child(list)
    }
}

/// What there is to choose in the filters: what this list has itself, and the rest as in a search.
struct FromLines {
    lines: Rc<RefCell<Arc<Lines>>>,
    known: FromCopy,
}

impl Offers for FromLines {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        FIELDS.iter().map(|(id, ..)| self.field(id, cx)).collect()
    }

    fn field(&self, id: &str, _: &App) -> FilterOn {
        let found = FIELDS.iter().find(|(it, ..)| *it == id);
        FilterOn {
            id: id.into(),
            name: found.map_or(id, |it| it.1).into(),
            control: found.map_or(Control::Choices, |it| it.2),
        }
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        let found = |id: Option<String>, name: Option<String>, count| {
            let name = name.unwrap_or("Someone".into());
            let choice = id.map(|id| Choice {
                name,
                ids: vec![id],
            });
            Found { choice, count }
        };
        let lines = self.lines.borrow();
        let mut all: Vec<Found> = match field {
            STATUS => {
                let all = lines.statuses().into_iter();
                all.map(|(name, count)| found(name.clone(), name, count))
                    .collect()
            }
            OWNER => {
                let me = &self.known.finder.read(cx).me;
                let all = lines.owners().into_iter();
                all.map(|(id, name, count)| match id.as_ref() == Some(me) {
                    true => found(
                        Some(CURRENT_USER.into()),
                        Some("Current user".into()),
                        count,
                    ),
                    false => found(id, name, count),
                })
                .collect()
            }
            _ => return self.known.options(field, test, cx),
        };
        all.sort_by_cached_key(|it| it.choice.as_ref().map(|it| it.name.to_lowercase()));
        all
    }

    fn look(&self, _: &str, _: &str, _: &App) -> ChoiceLook {
        ChoiceLook::Plain
    }

    fn me(&self, _: &App) -> String {
        CURRENT_USER.into()
    }

    fn week_start(&self, cx: &App) -> Weekday {
        self.known.week_start(cx)
    }
}
