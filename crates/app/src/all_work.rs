//! "All work": every work item that a query finds, as a table, with the filters next to it.

pub(crate) mod basic;
pub mod cell;
mod columns;
pub(crate) mod export;
mod saved;
mod side;
pub mod table;
#[cfg(test)]
pub(crate) mod tests;
pub mod tree;

use std::{
    cell::Cell,
    collections::HashSet,
    env,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, IntoElement, Pixels, Render, Role,
    SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::Questions,
    jql::{Order, Query, parse, write},
    model::{RefKind, Reference},
    query::{AnsweredBy, Results, SYSTEM_FILTERS, ask_jira, for_jira, is_history, run},
    session::Session,
    store::Viewed,
};
use serde::{Deserialize, Serialize};

use self::table::{WorkTable, WorkTableEvent};
use crate::{
    board::BoardArea,
    edit::why,
    jql_editor::{self, JqlEditor, JqlEvent, Knows},
    shell::{LocalCopy, Shell, ago, thousands},
    theme::ActiveRoles,
    ui::{Note, notes_below, problem},
    waiting_dialog::WaitingDialog,
};

/// The setting with what was open last.
const LAST: &str = "app.all_work";
/// From this width on there is room for the list of filters beside the table.
const ROOMY: Pixels = px(640.);
/// Below this width, the buttons above the table have no text. The list of filters is not in it.
const TIGHT: Pixels = px(600.);
/// What "Refresh (3 new, 1 gone)" needs there, and how far an export is.
const REFRESH: Pixels = px(190.);
const EXPORTING: Pixels = px(340.);
/// After the last key, before a query runs that Jirst can answer.
const TYPING: Duration = Duration::from_millis(100);
/// After the last bit of scrolling, before the place is saved.
const SCROLLED: Duration = Duration::from_millis(500);

/// The filter that a search started from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Base {
    /// One of Jira's own, by its name.
    System(String),
    /// By its id.
    Filter(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    pub jql: String,
    pub base: Option<Base>,
}

impl Search {
    /// Everything, the newest first.
    pub fn everything() -> Search {
        let (name, jql) = SYSTEM_FILTERS[2];
        Search {
            jql: jql.into(),
            base: Some(Base::System(name.into())),
        }
    }

    /// The id of its filter, when that isn't one of Jira's own.
    fn filter(&self) -> Option<&str> {
        match self.base.as_ref()? {
            Base::Filter(id) => Some(id),
            Base::System(_) => None,
        }
    }
}

/// What is there again after a restart.
#[derive(Serialize, Deserialize)]
struct Saved {
    search: Search,
    /// The row that was at the top.
    top: usize,
    side_hidden: bool,
    /// Whether someone wants choices, and not JQL.
    #[serde(default = "yes")]
    basic: bool,
    /// The order without the sorts of the headers, as JQL.
    own_order: Option<String>,
    /// The query that its filter had when it was opened.
    #[serde(default)]
    filter_jql: Option<String>,
}

fn yes() -> bool {
    true
}

/// Why there are no rows.
enum Trouble {
    /// Only Jira can answer it.
    Offline,
    Refused(SharedString),
    /// Jirst can't read the query.
    Unreadable(SharedString),
}

/// What there is to say about the rows, next to how many there are.
struct Found {
    by: AnsweredBy,
    /// Everything it found, in order.
    all: Vec<u64>,
    /// Those that aren't copied, so there are no rows for them.
    not_here: Vec<u64>,
    complete: bool,
    failed: bool,
    only_copied_spaces: bool,
}

/// Jira is answering. It stops after the page it is at when this goes away.
pub(crate) struct Asking {
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Asking {
    pub fn new(stop: Arc<AtomicBool>, task: Task<()>) -> Asking {
        Asking { stop, _task: task }
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

pub struct AllWork {
    session: Session,
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    table: Entity<WorkTable>,
    editor: Entity<JqlEditor>,
    is_basic: bool,
    basic: basic::Controls,
    /// Its query has the order of the table.
    pub search: Search,
    /// What a third click on a header goes back to.
    own_order: Vec<Order>,
    /// The query that its filter had when it was opened. Another one is an edit.
    filter_jql: Option<String>,
    /// The new query of a filter, on its way to Jira.
    saving: Option<Entity<WaitingDialog>>,
    /// That query, or the one that was opened since.
    sent: Option<String>,
    save_focus: FocusHandle,
    /// The file that is being written.
    export: Option<export::Export>,
    export_focus: FocusHandle,
    stop_focus: FocusHandle,
    /// `None` until something answered this search or one before it.
    found: Option<Found>,
    /// The query of the rows on screen.
    shown: Option<Query>,
    trouble: Option<Trouble>,
    asking: Option<Asking>,
    /// How many more there would be, and how many fewer, if the search ran again.
    news: (usize, usize),
    /// What [`BoardArea::version`] was when the rows were compared last.
    version: u64,
    was_offline: bool,
    columns: columns::Known,
    asking_columns: Task<()>,
    sending_columns: Task<()>,
    /// How many changes of columns are on their way to Jira.
    sending: usize,
    /// Whether to ask for the columns after those.
    asks_after: bool,
    filters: Vec<Reference>,
    /// Ids of the filters that were used last. Using one of them again doesn't move it.
    recent: Vec<String>,
    is_side_hidden: bool,
    /// How wide it was drawn.
    width: Rc<Cell<Pixels>>,
    /// The row to scroll to after the first answer.
    top: Option<usize>,
    typing: Task<()>,
    scrolling: Task<()>,
    _editor: Subscription,
    _subscriptions: [Subscription; 2],
}

impl AllWork {
    pub fn new(
        shell: WeakEntity<Shell>,
        area: Entity<BoardArea>,
        copy: LocalCopy,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AllWork {
        let saved = copy.store.borrow().as_ref().and_then(|store| {
            let saved = store.setting(LAST).ok().flatten()?;
            serde_json::from_str::<Saved>(&saved).ok()
        });
        let saved = saved.unwrap_or_else(|| Saved {
            search: Search::everything(),
            top: 0,
            side_hidden: false,
            basic: true,
            own_order: None,
            filter_jql: None,
        });
        let table = cx.new(|cx| {
            let (shell, area, copy) = (shell.clone(), area.clone(), copy.clone());
            WorkTable::new("Work items", shell, area, copy, session, window, cx)
        });
        let following = cx.subscribe_in(&table, window, Self::on_table);
        // It works out what changed when it is drawn, so a hidden one does nothing.
        let watching = cx.observe(&area, |_, _, cx| cx.notify());
        let (editor, listening) = Self::editor(&saved.search.jql, &area, window, cx);
        let basic = basic::Controls::new(&area, window, cx);
        let mut this = AllWork {
            session: session.clone(),
            shell,
            area,
            copy,
            table,
            editor,
            is_basic: saved.basic,
            basic,
            own_order: order_of(saved.own_order.as_ref().unwrap_or(&saved.search.jql)),
            filter_jql: saved.filter_jql,
            saving: None,
            sent: None,
            save_focus: cx.focus_handle(),
            export: None,
            export_focus: cx.focus_handle(),
            stop_focus: cx.focus_handle(),
            search: saved.search,
            found: None,
            shown: None,
            trouble: None,
            asking: None,
            news: (0, 0),
            version: 0,
            was_offline: false,
            columns: columns::Known::default(),
            asking_columns: Task::ready(()),
            sending_columns: Task::ready(()),
            sending: 0,
            asks_after: false,
            filters: Vec::new(),
            recent: Vec::new(),
            is_side_hidden: saved.side_hidden,
            width: Rc::new(Cell::new(ROOMY)),
            top: Some(saved.top),
            typing: Task::ready(()),
            scrolling: Task::ready(()),
            _editor: listening,
            _subscriptions: [following, watching],
        };
        this.read_filters();
        this.read_columns(cx);
        this.ask_columns(cx);
        this
    }

    fn editor(
        jql: &str,
        area: &Entity<BoardArea>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<JqlEditor>, Subscription) {
        let knows = area.downgrade();
        let editor = cx.new(|cx| JqlEditor::new(jql, knows, window, cx));
        let listening = cx.subscribe_in(&editor, window, |this, _, event, _, cx| match event {
            JqlEvent::Changed => this.typed(cx),
            JqlEvent::Run => this.take_typed(cx),
            JqlEvent::Left => cx.notify(),
        });
        (editor, listening)
    }

    #[cfg(test)]
    pub fn jql(&self) -> &str {
        &self.search.jql
    }

    pub fn table(&self) -> &Entity<WorkTable> {
        &self.table
    }

    fn questions(&self, cx: &App) -> Option<Arc<dyn Questions>> {
        self.area.downgrade().questions(cx)
    }

    fn is_offline(&self, cx: &App) -> bool {
        self.area.read(cx).is_offline()
    }

    /// Without what this saves, only the next start is different.
    fn set(&self, setting: &str, value: String) {
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            let _ = store.set_setting(setting, &value);
        }
    }

    fn save(&self, cx: &App) {
        let saved = Saved {
            search: self.search.clone(),
            top: self.top.unwrap_or_else(|| self.table.read(cx).top(cx)),
            side_hidden: self.is_side_hidden,
            basic: self.is_basic,
            own_order: Some(write(&Query {
                clause: None,
                order: self.own_order.clone(),
            })),
            filter_jql: self.filter_jql.clone(),
        };
        if let Ok(saved) = serde_json::to_string(&saved) {
            self.set(LAST, saved);
        }
    }

    /// The search that is open.
    pub fn searched(&self) -> &Search {
        &self.search
    }

    /// The query of the open filter when someone opened it.
    pub fn filter_jql(&self) -> Option<&str> {
        self.filter_jql.as_deref()
    }

    /// Opens another search.
    pub fn search(&mut self, search: Search, window: &mut Window, cx: &mut Context<Self>) {
        self.come_back(search, None, window, cx);
    }

    /// Opens a search again in which someone changed the query of its filter, which was this.
    pub fn come_back(
        &mut self,
        search: Search,
        filter_jql: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.own_order = order_of(&search.jql);
        self.typing = Task::ready(());
        let is_other = self.search.filter() != search.filter();
        let was = filter_jql.unwrap_or_else(|| search.jql.clone());
        self.filter_jql = search.filter().map(|_| was);
        // Only what is typed from here on is someone's own.
        self.sent = Some(search.jql.clone());
        self.search = search;
        if let Some(id) = self.search.filter().map(String::from) {
            if let Some(store) = self.copy.store.borrow_mut().as_mut() {
                let _ = store.view(&Viewed::Filter(id), Utc::now());
            }
            self.read_filters();
        }
        self.write_query(window, cx);
        if is_other {
            self.show_columns(cx);
            self.ask_columns(cx);
        }
        self.top = Some(0);
        self.run(cx);
        self.save(cx);
    }

    /// Shows the query, in the editor and as choices.
    fn write_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An editor has no other way to get another text.
        (self.editor, self._editor) = Self::editor(&self.search.jql, &self.area, window, cx);
        self.show_basic(window, cx);
        cx.notify();
    }

    /// Something else than the editor changed the query.
    fn rewritten(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        self.write_query(window, cx);
        self.top = Some(0);
        self.run(cx);
        self.save(cx);
    }

    /// Runs what someone types when Jirst can answer it. Jira only gets what they finished.
    fn typed(&mut self, cx: &mut Context<Self>) {
        // The editor can also have something else to say.
        cx.notify();
        let jql = self.editor.read(cx).text();
        if jql.trim() == self.search.jql {
            return;
        }
        self.typing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let _ = this.update(cx, |this, cx| {
                let area = this.area.downgrade();
                if parse(&jql).is_ok_and(|query| is_history(&query) || area.can_answer(&query, cx))
                {
                    this.take_typed(cx);
                }
            });
        });
    }

    fn take_typed(&mut self, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let jql = self.editor.read(cx).text().trim().to_string();
        if jql != self.search.jql {
            self.own_order = order_of(&jql);
            self.search.jql = jql;
            self.top = Some(0);
            self.save(cx);
        }
        self.run(cx);
    }

    fn on_table(
        &mut self,
        table: &Entity<WorkTable>,
        event: &WorkTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkTableEvent::Opened(_) | WorkTableEvent::Moved(_) | WorkTableEvent::Ticked => {
                let shell = self.shell.clone();
                let _ = shell.update(cx, |shell, cx| shell.on_work_table(event, window, cx));
            }
            WorkTableEvent::Sorted => {
                // Also what someone typed and didn't run yet.
                let typed = self.editor.read(cx).text().trim().to_string();
                if !self.shows_basic() && typed != self.search.jql {
                    if parse(&typed).is_err() {
                        // It keeps the text and says what is wrong.
                        return self.take_typed(cx);
                    }
                    self.own_order = order_of(&typed);
                    self.search.jql = typed;
                }
                let sorts = table.read(cx).sorts(cx).to_vec();
                let order = match sorts.is_empty() {
                    true => self.own_order.clone(),
                    false => self.columns.order(&sorts),
                };
                if let Ok(mut query) = parse(&self.search.jql) {
                    query.order = order;
                    self.search.jql = write(&query);
                    self.rewritten(window, cx);
                }
            }
            WorkTableEvent::ColumnsChanged => self.columns_changed(cx),
            WorkTableEvent::WidthsChanged => self.save_widths(cx),
            WorkTableEvent::Scrolled => {
                self.scrolling = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SCROLLED).await;
                    let _ = this.update(cx, |this, cx| this.save(cx));
                });
            }
            // It has no children or groups.
            WorkTableEvent::Toggled(..)
            | WorkTableEvent::Create(_)
            | WorkTableEvent::Dropped { .. }
            | WorkTableEvent::Ranked(..) => {}
        }
    }

    /// Answers the search again, from the local copy when that can.
    /// With `JIRST_TIMING=1`, prints how long that took.
    fn run(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let started = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        let query = match parse(&self.search.jql) {
            Ok(query) => query,
            Err(error) => {
                self.asking = None;
                self.trouble = Some(Trouble::Unreadable(error.message.into()));
                return;
            }
        };
        self.show_sorts(&query, cx);
        let here = match self.answer(&query, cx) {
            Some(here) => here,
            // It runs as soon as the index is read.
            None => return,
        };
        match here {
            Ok(results) => {
                self.asking = None;
                self.show(query, results, cx);
                if let Some(started) = started {
                    println!("search: {} ms", started.elapsed().as_millis());
                }
            }
            Err(part) => self.ask(query, part, false, cx),
        }
    }

    /// What the local copy says, or the part of the query that only Jira can answer.
    fn answer(&self, query: &Query, cx: &App) -> Option<Result<Results, String>> {
        if is_history(query) {
            return Some(Ok(self.viewed(query, cx)?));
        }
        let area = self.area.read(cx);
        let (names, index) = (area.names()?, area.index()?);
        Some(run(query, names, index, Utc::now()).map_err(|it| it.part))
    }

    /// What was opened in Jirst.
    fn viewed(&self, query: &Query, cx: &App) -> Option<Results> {
        let store = self.copy.store.borrow();
        let viewed = store.as_ref()?.viewed().unwrap_or_default().into_iter();
        let viewed = viewed.filter_map(|(it, _)| match it {
            Viewed::Item(id) => Some(id),
            _ => None,
        });
        let mut viewed: Vec<u64> = viewed.collect();
        let mut results = self.in_order(&[], &viewed, cx)?;
        match query.order.first() {
            Some(order) if !order.field.eq_ignore_ascii_case("lastViewed") => {
                return self.in_order(&query.order, &viewed, cx);
            }
            Some(order) if order.descending == Some(false) => viewed.reverse(),
            _ => {}
        }
        results.ids = viewed;
        Some(results)
    }

    /// Sorts work items here. `None` when only Jira can.
    fn in_order(&self, order: &[Order], ids: &[u64], cx: &App) -> Option<Results> {
        let area = self.area.read(cx);
        let query = Query {
            clause: None,
            order: order.to_vec(),
        };
        let mut results = run(&query, area.names()?, area.index()?, Utc::now()).ok()?;
        let these: HashSet<u64> = ids.iter().copied().collect();
        results.ids.retain(|id| these.contains(id));
        Some(results)
    }

    /// Has Jira answer it. Until then there is its last answer, or else the old rows.
    fn ask(&mut self, query: Query, part: String, all: bool, cx: &mut Context<Self>) {
        let jql = for_jira(&query);
        if !all {
            let store = self.copy.store.borrow();
            let last = store.as_ref().and_then(|it| it.answer(&jql).ok()?);
            drop(store);
            match last.or_else(|| self.sorted(&query, cx)) {
                Some(last) => self.show(query.clone(), last, cx),
                None => self.table.update(cx, |table, cx| table.set_old(true, cx)),
            }
        }
        let is_answered = self.shown.as_ref() == Some(&query);
        let questions = self.questions(cx).filter(|_| !self.is_offline(cx));
        let Some(questions) = questions else {
            self.asking = None;
            if !is_answered {
                self.trouble = Some(Trouble::Offline);
            }
            return;
        };
        let index = self.area.read(cx).index();
        let here: HashSet<u64> = index
            .into_iter()
            .flat_map(|it| it.iter())
            .map(|it| it.id)
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, asked) = (stop.clone(), query.clone());
        let answering = cx.background_spawn(async move {
            let is_here = |id| here.contains(&id);
            let more = |_: &Results| all && !stopped.load(Relaxed);
            ask_jira(&*questions, &asked, &part, is_here, Utc::now(), more)
        });
        let task = cx.spawn(async move |this, cx| {
            let answer = answering.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                match answer {
                    Ok(results) => {
                        if let Some(store) = this.copy.store.borrow_mut().as_mut() {
                            // Then it is asked again next time.
                            let _ = store.save_answer(&jql, &results);
                        }
                        this.show(query, results, cx);
                    }
                    // Its last answer says how old it is.
                    Err(_) if is_answered => {}
                    Err(ApiError::Offline) => this.trouble = Some(Trouble::Offline),
                    Err(error) => this.trouble = Some(Trouble::Refused(why(&error).into())),
                }
                cx.notify();
            });
        });
        self.trouble = None;
        self.asking = Some(Asking::new(stop, task));
    }

    /// The rows on screen in another order, when only that is different.
    fn sorted(&self, query: &Query, cx: &App) -> Option<Results> {
        let shown = self.shown.as_ref().filter(|it| it.clause == query.clause)?;
        let found = self.found.as_ref().filter(|it| it.complete)?;
        let ids = match shown.order == query.order {
            true => found.all.clone(),
            false => {
                let here = self.table.read(cx).ids(cx);
                let mut ids = self.in_order(&query.order, here, cx)?.ids;
                // Nobody knows where these belong.
                ids.extend(&found.not_here);
                ids
            }
        };
        Some(Results {
            ids,
            by: found.by.clone(),
            missing: found.not_here.len(),
            complete: true,
            failed: false,
            only_copied_spaces: false,
        })
    }

    fn show(&mut self, query: Query, results: Results, cx: &mut Context<Self>) {
        let Results {
            mut ids,
            by,
            missing,
            complete,
            failed,
            only_copied_spaces,
        } = results;
        let (all, mut not_here) = (ids.clone(), Vec::new());
        if missing > 0 {
            // Nothing can be shown of them. A line below the table counts them.
            let index = self.area.read(cx).index();
            let is_here = |id: &u64| index.is_some_and(|index| index.item(*id).is_some());
            (ids, not_here) = ids.into_iter().partition(is_here);
        }
        self.found = Some(Found {
            by,
            all,
            not_here,
            complete,
            failed,
            only_copied_spaces,
        });
        self.shown = Some(query);
        self.trouble = None;
        self.news = (0, 0);
        let top = self.top.take();
        self.table.update(cx, |table, cx| {
            table.set_old(false, cx);
            table.show(ids, cx);
            if let Some(top) = top {
                table.scroll_to(top, cx);
            }
        });
        cx.notify();
    }

    /// Shows in the headers how the query sorts.
    fn show_sorts(&self, query: &Query, cx: &mut Context<Self>) {
        let sorts = match self.area.read(cx).names() {
            Some(names) => columns::sorts(query, |name| {
                names.field_called(name).map(|id| id.to_string())
            }),
            None => Vec::new(),
        };
        let is_own = query.order == self.own_order;
        self.table
            .update(cx, |table, cx| table.set_sorts(sorts, is_own, cx));
    }

    /// Takes in what sync or an edit changed. The rows stay where they are.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_offline = self.is_offline(cx);
        if self.was_offline != is_offline {
            self.was_offline = is_offline;
            self.show_columns(cx);
            if !is_offline {
                self.ask_columns(cx);
                if matches!(self.trouble, Some(Trouble::Offline)) {
                    self.run(cx);
                }
            }
        }
        let area = self.area.read(cx);
        let version = area.version();
        if self.version == version || area.index().is_none() || area.names().is_none() {
            return;
        }
        let is_first = self.version == 0;
        self.version = version;
        let is_copying = area.is_copying();
        self.read_names(cx);
        self.table.update(cx, |table, cx| table.news(cx));
        if is_first {
            self.show_basic(window, cx);
        }
        if is_first || self.found.is_none() {
            return self.run(cx);
        }
        let Some(query) = &self.shown else { return };
        // Asking Jira again after every change is too much.
        let Some(Ok(results)) = self.answer(query, cx) else {
            return cx.notify();
        };
        let query = query.clone();
        if is_copying {
            // There is nothing to keep in its place yet.
            return self.show(query, results, cx);
        }
        let shown: HashSet<u64> = self.table.read(cx).ids(cx).iter().copied().collect();
        let now: HashSet<u64> = results.ids.iter().copied().collect();
        self.news = (
            now.difference(&shown).count(),
            shown.difference(&now).count(),
        );
        cx.notify();
    }

    /// Reads what the site calls things.
    fn read_names(&mut self, cx: &mut Context<Self>) {
        {
            let store = self.copy.store.borrow();
            let Some(store) = store.as_ref() else { return };
            if let Ok(fields) = store.references(RefKind::Field) {
                self.columns.fields = fields;
            }
            self.columns.words = store.jql_words().unwrap_or_default();
        }
        self.read_filters();
        self.show_columns(cx);
    }

    fn toggle_side(&mut self, cx: &mut Context<Self>) {
        self.is_side_hidden = !self.is_side_hidden;
        self.save(cx);
        cx.notify();
    }

    /// What someone has to know about the rows.
    fn notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let mut notes = Vec::new();
        let mut add = |text: String, detail: &str, button: Option<Button>| {
            notes.push(Note {
                text: text.into(),
                detail: detail.to_string().into(),
                is_problem: false,
                button,
            });
        };
        if self.area.read(cx).is_copying() {
            let text = "Still copying. Some work items may be missing.";
            add(text.into(), "", None);
        }
        let Some(found) = self.found.as_ref().filter(|_| self.trouble.is_none()) else {
            return notes;
        };
        let small =
            |id: &'static str, label: &'static str| Button::new(id).link().xsmall().label(label);
        let is_idle = self.asking.is_none() && !self.is_offline(cx);
        if let AnsweredBy::Jira { part, at } = &found.by {
            let again = is_idle.then(|| {
                small("ask-again", "Ask again").on_click(cx.listener(|this, _, _, cx| this.run(cx)))
            });
            add(
                format!("Jira answered this {}", ago(*at, Utc::now())),
                part,
                again,
            );
            if !found.complete {
                let count = self.table.read(cx).ids(cx).len() + found.not_here.len();
                let rest = is_idle.then(|| {
                    small("load-rest", "Load the rest")
                        .on_click(cx.listener(|this, _, _, cx| this.load_rest(cx)))
                });
                let detail = match found.failed {
                    true => "Jira stopped answering halfway.",
                    false => "",
                };
                let count = thousands(count as u64);
                add(format!("Only the first {count} are here"), detail, rest);
            }
        }
        if found.only_copied_spaces {
            add("Only the spaces you copied are here".into(), "", None);
        }
        match found.not_here.len() {
            0 => {}
            1 => add("1 work item isn't copied yet".into(), "", None),
            count => {
                let count = thousands(count as u64);
                add(format!("{count} work items aren't copied yet"), "", None);
            }
        }
        notes
    }

    fn load_rest(&mut self, cx: &mut Context<Self>) {
        let part = self.found.as_ref().and_then(|found| match &found.by {
            AnsweredBy::Jira { part, .. } => Some(part.clone()),
            AnsweredBy::Jirst => None,
        });
        if let Some((query, part)) = self.shown.clone().zip(part) {
            self.ask(query, part, true, cx);
            cx.notify();
        }
    }

    /// Whether there is no room for text on the buttons above the table.
    fn is_tight(&self) -> bool {
        let width = self.width.get();
        let (new, gone) = self.news;
        let is_exporting = self.export.as_ref().is_some_and(|it| it.has_text());
        let taken = [
            (width >= ROOMY && !self.is_side_hidden, side::WIDTH),
            (new + gone > 0, REFRESH),
            (is_exporting, EXPORTING),
        ];
        let taken = taken.into_iter().filter(|(is_there, _)| *is_there);
        taken.fold(width, |room, (_, takes)| room - takes) < TIGHT
    }

    /// How many there are, and what can be done with all of them.
    fn count_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.table.read(cx).ids(cx).len();
        let text = match (&self.found, &self.trouble) {
            _ if self.asking.is_some() => "Jira is answering this".into(),
            (Some(_), None) if count == 1 => "1 work item".into(),
            (Some(_), None) => format!("{} work items", thousands(count as u64)),
            (None, None) => "Loading work items".into(),
            _ => String::new(),
        };
        let (new, gone) = self.news;
        let refresh = (new + gone > 0).then(|| {
            let parts = [(new, "new"), (gone, "gone")].into_iter();
            let parts = parts.filter(|(count, _)| *count > 0);
            let parts = parts.map(|(count, what)| format!("{} {what}", thousands(count as u64)));
            let label = format!("Refresh ({})", parts.collect::<Vec<_>>().join(", "));
            Button::new("refresh")
                .small()
                .icon(IconName::RefreshCw)
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| this.run(cx)))
        });
        let is_sending = (self.sending > 0).then(|| "The last change is still being saved".into());
        let why_not = self.why_fixed(cx).or(is_sending);
        let configure = Button::new("configure-columns")
            .ghost()
            .small()
            .icon(IconName::Columns2)
            .accessibility_label("Configure columns")
            .map(|button| match self.is_tight() {
                true => button.tooltip("Configure columns"),
                false => button.label("Configure columns"),
            })
            .disabled(why_not.is_some())
            .when_some(why_not, |button, why| button.tooltip(why))
            .on_click(cx.listener(|this, _, window, cx| this.configure(window, cx)));
        h_flex()
            .flex_shrink_0()
            .h_10()
            .px_4()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .id("count")
                    .aria_label(text.clone())
                    .whitespace_nowrap()
                    .text_color(cx.roles().text_muted)
                    .child(text)
                    .test_support(),
            )
            .children(refresh)
            .child(div().flex_1())
            .children(self.export_line(cx))
            .children(self.save_new(cx))
            .child(configure)
            .child(self.export_button(cx))
    }

    fn query_line(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // As high as the first line of the input, which grows.
        let beside = || h_flex().flex_shrink_0().h_8();
        let (icon, label) = match self.is_side_hidden {
            true => (IconName::PanelLeftOpen, "Show filters"),
            false => (IconName::PanelLeftClose, "Hide filters"),
        };
        let toggle = Button::new("toggle-filters")
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(cx.roles().text_muted))
            .accessibility_label(label)
            .tooltip(label)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_side(cx)));
        let toggle = (self.width.get() >= ROOMY).then(|| beside().child(toggle));
        let is_basic = self.shows_basic();
        let editor = self.editor.read(cx);
        let wrong = editor.wrong().filter(|_| !is_basic).map(String::from);
        let search = match is_basic {
            true => self.basic_line(cx).into_any_element(),
            false => self.editor.clone().into_any_element(),
        };
        let is_everything = parse(&self.search.jql).is_ok_and(|it| it.clause.is_none());
        let clear = (is_basic && !is_everything).then(|| {
            let clear = Button::new("clear-all")
                .link()
                .small()
                .label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| {
                this.search(Search::everything(), window, cx);
            }))
        });
        let help = (!is_basic).then(|| beside().child(jql_editor::help("jql-help")));
        v_flex()
            .flex_shrink_0()
            .px_4()
            .pt_2()
            .gap_1()
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .text_sm()
                    .children(toggle)
                    .child(div().flex_1().min_w_0().child(search))
                    .children(clear.map(|it| beside().child(it)))
                    .children(help)
                    .child(beside().child(self.modes(cx))),
            )
            .children(wrong.map(|text| problem(text, cx)))
            .children(self.too_complex(cx))
    }

    /// Instead of the table.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_copying = self.area.read(cx).is_copying();
        let (title, text): (&str, SharedString) = match &self.trouble {
            Some(Trouble::Offline) => (
                "Jira has to answer this, and there's no connection",
                "It runs by itself when the connection is back.".into(),
            ),
            Some(Trouble::Refused(reason)) => ("Jira doesn't accept this query", reason.clone()),
            Some(Trouble::Unreadable(reason)) => ("Jirst can't read this query", reason.clone()),
            None => {
                self.found.as_ref().filter(|_| self.asking.is_none())?;
                if !self.table.read(cx).ids(cx).is_empty() {
                    return None;
                }
                match is_copying {
                    true => (
                        "No work items yet",
                        "They come in while Jirst copies the site.".into(),
                    ),
                    false => ("No work items match", "Try a wider search.".into()),
                }
            }
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        let is_everything = parse(&self.search.jql).is_ok_and(|it| it.clause.is_none());
        let clear = (!is_everything).then(|| {
            let clear = Button::new("clear-filters").label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| {
                this.search(Search::everything(), window, cx);
            }))
        });
        let empty = Empty::new().header(header);
        let empty = empty.when_some(clear, |empty, clear| {
            let buttons = h_flex().justify_center().child(clear);
            empty.content(EmptyContent::new().child(buttons))
        });
        let nothing = div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .size_full()
            .child(empty)
            .test_support();
        Some(nothing.into_any_element())
    }
}

fn order_of(jql: &str) -> Vec<Order> {
    parse(jql).map_or(Vec::new(), |it| it.order)
}

impl Render for AllWork {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area.read(cx);
        if area.version() != self.version || area.is_offline() != self.was_offline {
            cx.defer_in(window, |this, window, cx| this.follow(window, cx));
        }
        let content = match self.nothing(cx) {
            Some(nothing) => nothing,
            None => self.table.clone().into_any_element(),
        };
        let notes = notes_below(self.notes(cx), cx);
        let is_roomy = self.width.get() >= ROOMY;
        let side = (is_roomy && !self.is_side_hidden).then(|| self.side(cx));
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let measure = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let was = width.replace(bounds.size.width);
            if was != bounds.size.width {
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
            }
        };
        let all = h_flex().size_full().items_start().on_prepaint(measure);
        all.children(side).child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .children(self.filter_line(cx))
                .child(self.query_line(cx))
                .child(self.count_line(cx))
                .child(div().flex_1().min_h_0().child(content))
                .children(notes.map(|notes| div().pt_2().child(notes))),
        )
    }
}
