//! The list of a space: its work items in rows, below their parent and in groups. With bars beside
//! them it is the timeline of a space or board.

pub(crate) mod change;
mod format;
pub(crate) mod new_row;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod timeline;
mod toolbar;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Pixels, Render, Role, SharedString,
    Subscription, Task, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        ElementExt,
        button::Button,
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    api::ApiError,
    facts::Index,
    jql::{Query, parse, write},
    model::{RefKind, Reference},
    query::{Basic, Choice, FieldFilter, ask_jira},
    rows::{self, Column, Row, RowsView, Sort},
    search::{self, FoundIn},
    session::Session,
    timeline::TimelineView,
};
use serde::{Deserialize, Serialize};

use self::{format::Format, new_row::NewRow, timeline::Time};
use super::views::{Chosen, Views, with_real_id};
use crate::{
    all_work::{
        Asking,
        basic::InSpaces,
        table::{WorkTable, WorkTableEvent},
        tree::{NewAt, Tree, WORK, work},
    },
    board::BoardArea,
    edit::why,
    filter_bar::{Adding, FilterBar, FilterChanged, empty_name},
    jql_editor::{JqlEditor, JqlEvent, Knows},
    screens::Only,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::notes_below,
};

/// Its tab is there once this is true, and that of the timeline.
pub const READY: bool = true;

/// After the last key, before the rows follow.
const TYPING: Duration = Duration::from_millis(200);
const OFFLINE: &str = "Jira has to answer this, and there's no connection";
const OFFLINE_MORE: &str = "It runs by itself when the connection is back.";
/// The filters that always have a button.
const ALWAYS: [&str; 3] = ["assignee", "issuetype", "status"];

/// How someone wants to see the list of a space.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListView {
    pub rows: RowsView,
    /// Also [`WORK`], which is always the first.
    pub columns: Vec<Column>,
    pub filter: Basic,
    /// In place of `filter`, which is there again when this goes.
    pub jql: Option<String>,
    /// Only on a timeline. It has the rows and columns of above.
    pub time: Option<TimelineView>,
    /// The filters of the board that are on. Their ids are those of [`CustomFilter`].
    ///
    /// [`CustomFilter`]: jirst_core::board::CustomFilter
    pub custom: Vec<u64>,
}

impl ListView {
    /// Without the rows that are closed, which nobody saves as a view.
    fn to_save(&self) -> ListView {
        let mut view = self.clone();
        view.rows.closed.clear();
        view
    }
}

/// What a list has until someone chooses columns.
fn usual(category: Option<&str>) -> Vec<Column> {
    let after = [
        "assignee", "duedate", "priority", "labels", "created", "updated", "reporter",
    ];
    let ids = [WORK, "status"].into_iter().chain(category).chain(after);
    let column = |id: &str| Column {
        field: id.into(),
        width: None,
    };
    ids.map(column).collect()
}

/// What Jira found with a query.
struct Answer {
    jql: String,
    /// Or why it refused.
    ids: Result<HashSet<u64>, SharedString>,
    /// Which part Jirst can't answer.
    part: String,
    at: chrono::DateTime<Utc>,
    failed: bool,
}

/// What a button in the toolbar has open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choosing {
    Group,
    Column,
}

pub struct List {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    space: String,
    /// The key and whether it is a business space. Those have categories.
    key: String,
    is_business: bool,
    board: Option<String>,
    /// The setting with its view.
    setting: String,
    /// When it is a timeline.
    time: Option<Time>,
    /// Only these, whatever the filter says.
    only: Option<Only>,
    table: Entity<WorkTable>,
    view: ListView,
    views: Entity<Views<ListView>>,
    words: Entity<InputState>,
    bar: Entity<FilterBar>,
    offers: Rc<InSpaces>,
    editor: Option<(Entity<JqlEditor>, Subscription)>,
    /// Every field of the site.
    fields: Vec<Reference>,
    /// The rows on screen, how many work items are in them, and how many finished ones aren't.
    shown: Vec<Row>,
    total: usize,
    done_hidden: usize,
    /// How many more there would be, and how many fewer, if it looked again. Both can be 0 when
    /// only their places are different.
    news: Option<(usize, usize)>,
    /// Someone made or moved something, so the rows follow at once.
    wanted: bool,
    adding: Option<(NewAt, Entity<NewRow>)>,
    choosing: Option<(Choosing, Adding)>,
    format: Format,
    /// How wide everything below the toolbar was drawn.
    room: Rc<Cell<Pixels>>,
    answer: Option<Answer>,
    /// With the query.
    asking: Option<(String, Asking)>,
    /// Why there are no rows, and more about it.
    trouble: Option<(&'static str, SharedString)>,
    /// What [`BoardArea::version`] was when the rows were compared last.
    version: u64,
    was_offline: bool,
    typing: Task<()>,
    _subscriptions: [Subscription; 5],
}

impl List {
    pub fn new(
        (space, board, only): (&str, Option<&str>, Option<&Only>),
        is_timeline: bool,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Self>,
        this: WeakEntity<Shell>,
    ) -> List {
        let (area, copy) = (shell.board_area.clone(), shell.copy.clone());
        let session: &Session = shell.session();
        let known = shell.spaces().iter().find(|it| it.id == space);
        let json = known.map(|it| &it.json);
        let text = |name: &str| json.and_then(|it| it[name].as_str()).unwrap_or_default();
        let (key, is_business) = (
            text("key").to_string(),
            text("projectTypeKey") == "business",
        );
        // The timeline of a board is about that board, and a list always about the space.
        let (kind, place) = match is_timeline {
            true => ("timeline", board.unwrap_or(space)),
            false => ("list", space),
        };
        let setting = format!("app.{kind}.{place}");
        let mut waits_for_kind = false;
        let view = saved(&copy, &setting).unwrap_or_else(|| {
            let store = copy.store.borrow();
            let settings = store.as_ref().zip(board);
            let settings = settings.and_then(|(it, board)| it.board_settings(board).ok()?);
            waits_for_kind = board.is_some() && settings.is_none();
            match is_timeline {
                true => timeline::first_view(settings.as_ref()),
                false => ListView::default(),
            }
        });
        let table = {
            let (area, copy) = (area.clone(), copy.clone());
            let name = if is_timeline { "Work" } else { "List" };
            cx.new(|cx| WorkTable::new(name, this.clone(), area, copy, session, window, cx))
        };
        let views = cx.new(|_| Views::<ListView>::new(kind, place, copy.clone()));
        let here = Choice {
            name: key.clone(),
            ids: vec![space.into()],
        };
        let offers = Rc::new(InSpaces::one(area.downgrade(), here));
        let bar = cx.new(|cx| FilterBar::new(offers.clone(), true, cx.focus_handle()));
        let hint = format!("Search this {kind}");
        let words = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let subscriptions = [
            cx.subscribe_in(&table, window, Self::on_table),
            // It works out what changed when it is drawn, so a hidden one does nothing.
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
                let FilterChanged(filter) = event;
                this.set_filter(filter.clone(), window, cx);
            }),
            cx.subscribe_in(&words, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.after_typing(Self::take_words, window, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.take_words(window, cx),
                InputEvent::Focus => {}
            }),
            cx.subscribe_in(&views, window, |this, _, event, window, cx| {
                let Chosen(view) = event;
                this.view = view.clone();
                this.show_controls(window, cx);
                this.changed(cx);
            }),
        ];
        let mut list = List {
            shell: this,
            area,
            copy,
            space: space.into(),
            key,
            is_business,
            board: board.map(String::from),
            setting,
            time: None,
            only: only.cloned(),
            table,
            view,
            views,
            words,
            bar,
            offers,
            editor: None,
            fields: Vec::new(),
            shown: Vec::new(),
            total: 0,
            done_hidden: 0,
            news: None,
            wanted: false,
            adding: None,
            choosing: None,
            format: Format::new(space, session),
            room: Rc::default(),
            answer: None,
            asking: None,
            trouble: None,
            version: 0,
            was_offline: false,
            typing: Task::ready(()),
            _subscriptions: subscriptions,
        };
        list.read_formats();
        if is_timeline {
            list.add_time(waits_for_kind, window, cx);
        }
        list
    }

    pub fn table(&self) -> &Entity<WorkTable> {
        &self.table
    }

    /// It is on screen again. The same space can have a list on another board, and what someone
    /// changed there counts here too.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.watch_again();
        self.read_formats();
        self.show_formats(cx);
        if let Some(view) = saved(&self.copy, &self.setting).filter(|it| *it != self.view) {
            self.view = view;
            self.views.update(cx, |views, _| views.read_again());
            // Then it takes in everything, as the first time.
            self.version = 0;
            cx.notify();
        }
    }

    /// Does something once nobody types for a moment.
    fn after_typing(
        &mut self,
        act: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.typing = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let _ = this.update_in(cx, act);
        });
    }

    fn take_words(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let words = self.words.read(cx).value().trim().to_string();
        if self.view.filter.text != words {
            self.view.filter.text = words;
            self.changed(cx);
        }
    }

    fn set_filter(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Self>) {
        let fields = &mut self.view.filter.fields;
        match fields.iter_mut().find(|it| it.field == filter.field) {
            Some(old) => *old = filter,
            None => fields.push(filter),
        }
        fields.retain(|it| !it.test.is_empty());
        self.show_controls(window, cx);
        self.changed(cx);
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view.filter = Basic::default();
        self.view.custom.clear();
        if self.view.jql.is_some() {
            self.view.jql = Some(String::new());
        }
        self.show_controls(window, cx);
        self.changed(cx);
    }

    /// Changes the query in place of the filters, or `None` to go back to those.
    fn set_jql(&mut self, jql: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.view.jql = jql;
        self.show_controls(window, cx);
        self.changed(cx);
    }

    /// Puts what the view says in the fields and buttons.
    fn show_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let Basic { text, fields, .. } = self.view.filter.clone();
        self.words.update(cx, |words, cx| {
            if words.value().trim() != text.trim() {
                words.set_value(text, window, cx);
            }
        });
        let always = ALWAYS.map(String::from).to_vec();
        self.bar
            .update(cx, |bar, cx| bar.show(always, fields, window, cx));
        let is_same = |(editor, _): &(Entity<JqlEditor>, Subscription)| {
            self.view.jql.as_ref() == Some(&editor.read(cx).text())
        };
        if self.editor.as_ref().is_some_and(is_same) {
            return;
        }
        // An editor has no other way to get another text.
        self.editor = self.view.jql.clone().map(|jql| {
            let knows = self.area.downgrade();
            let editor = cx.new(|cx| JqlEditor::new(&jql, knows, window, cx));
            let listening =
                cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                    JqlEvent::Changed => {
                        this.after_typing(Self::take_typed, window, cx);
                        cx.notify();
                    }
                    JqlEvent::Run => this.take_query(cx),
                    JqlEvent::Left => cx.notify(),
                });
            (editor, listening)
        });
    }

    /// Runs what someone types when Jirst can answer it. Jira only gets what they finished.
    fn take_typed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some((editor, _)) = &self.editor else {
            return;
        };
        let jql = editor.read(cx).text();
        let area = self.area.downgrade();
        if parse(&jql).is_ok_and(|query| area.can_answer(&query, cx)) {
            self.take_query(cx);
        }
    }

    fn take_query(&mut self, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        if let Some((editor, _)) = &self.editor {
            self.view.jql = Some(editor.read(cx).text().trim().to_string());
            self.changed(cx);
        }
    }

    /// Someone wants to see something else.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        self.show_columns(cx);
        self.refresh(cx);
    }

    fn save(&self, cx: &mut Context<Self>) {
        // Which dates a timeline starts with isn't known yet, and what is saved stays.
        if self.time.as_ref().is_some_and(|it| it.waits_for_kind) {
            return;
        }
        if let Ok(view) = serde_json::to_string(&self.view)
            && let Some(store) = self.copy.store.borrow_mut().as_mut()
        {
            // Without it, only the next start is different.
            let _ = store.set_setting(&self.setting, &view);
        }
        let now = self.view.to_save();
        self.views.update(cx, |views, cx| views.set_now(now, cx));
    }

    fn name_of(&self, field: &str, cx: &App) -> String {
        let names = self.area.read(cx).names();
        let name = names.map(|names| names.field_name(field).to_string());
        name.unwrap_or_else(|| field.into())
    }

    /// Puts the columns in the table, and shows what it is sorted by.
    fn show_columns(&mut self, cx: &mut Context<Self>) {
        let columns = &mut self.view.columns;
        let at = columns.iter().position(|it| it.field == WORK);
        let first = at.map(|at| columns.remove(at)).unwrap_or(Column {
            field: WORK.into(),
            width: None,
        });
        columns.insert(0, first);
        let of_site = |id: &str| self.fields.iter().find(|it| it.id == id).cloned();
        let fields = self.view.columns.iter().filter_map(|it| match &*it.field {
            WORK => Some(work()),
            id => of_site(id),
        });
        let fields: Vec<Reference> = fields.collect();
        let widths = self.view.columns.iter();
        let widths = widths.filter_map(|it| Some((it.field.clone(), it.width?)));
        let widths: HashMap<String, f32> = widths.collect();
        let sortable = fields.iter().map(|it| it.id.clone()).collect();
        let sort = self.view.rows.sort.as_ref().map(|it| match &*it.field {
            "summary" => (WORK.to_string(), it.down),
            field => (field.to_string(), it.down),
        });
        let is_by_rank = sort.is_none();
        self.table.update(cx, |table, cx| {
            table.set_widths(widths, cx);
            table.set_columns(fields, sortable, None, cx);
            table.set_sorts(sort.into_iter().collect(), is_by_rank, cx);
        });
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
                // A list has one order. With Shift the last one counts.
                let sort = table.read(cx).sorts(cx).last().cloned();
                self.view.rows.sort = sort.map(|(field, down)| Sort {
                    field: match &*field {
                        WORK => "summary".into(),
                        _ => field,
                    },
                    down,
                });
                self.changed(cx);
            }
            WorkTableEvent::ColumnsChanged | WorkTableEvent::WidthsChanged => {
                let table = table.read(cx);
                let columns = table.fields(cx).iter().map(|it| Column {
                    field: it.id.clone(),
                    width: table.widths(cx).get(&it.id).copied(),
                });
                self.view.columns = columns.collect();
                self.save(cx);
                cx.notify();
            }
            WorkTableEvent::Scrolled => {}
            WorkTableEvent::Toggled(row, open) => {
                self.view.rows.closed.retain(|it| it != row);
                if !open {
                    self.view.rows.closed.push(row.clone());
                }
                self.save(cx);
                self.refresh(cx);
            }
            WorkTableEvent::Create(at) => self.start_new(at.clone(), window, cx),
            WorkTableEvent::Dropped {
                items,
                target,
                place,
                under,
            } => self.dropped(items, *target, *place, *under, cx),
            WorkTableEvent::Ranked(item, end) => self.rank(*item, *end, cx),
        }
    }

    /// Everything that can be in the list.
    fn scope(&self, cx: &App) -> Vec<u64> {
        if let Some((_, only)) = &self.only {
            return only.clone();
        }
        if let Some(time) = &self.time {
            return time.work.items.clone();
        }
        let index = self.area.read(cx).index();
        let items = index.into_iter().flat_map(|it| it.iter());
        let is_here = |it: &&_| in_space(it, &self.space);
        items.filter(is_here).map(|it| it.id).collect()
    }

    /// What the filter leaves. `Ok(None)` without one, and `Err` while there is no answer.
    fn matches(&mut self, cx: &mut Context<Self>) -> Result<Option<HashSet<u64>>, ()> {
        self.trouble = None;
        if self.only.is_some() {
            return Ok(None);
        }
        if let Some(jql) = self.view.jql.clone() {
            return self.answer(&jql, cx);
        }
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return Err(());
        };
        let words = self.view.filter.text.trim();
        let found = (!words.is_empty()).then(|| {
            let store = self.copy.store.borrow();
            let hits = store
                .as_ref()
                .and_then(|store| search::find(words, index, store, usize::MAX).ok());
            let hits = hits.unwrap_or_default().into_iter();
            let hits = hits.filter(|it| it.found_in != FoundIn::Comments);
            hits.map(|it| it.id).collect::<HashSet<u64>>()
        });
        if self.view.filter.fields.is_empty() {
            (self.asking, self.answer) = (None, None);
            return Ok(found);
        }
        let fields = Basic {
            fields: self.view.filter.fields.clone(),
            ..Basic::default()
        };
        match fields.to_query().bind(names, index, Utc::now()) {
            Ok(bound) => {
                let items = index.iter().filter(|it| bound.matches(it)).map(|it| it.id);
                let items = items.filter(|id| found.as_ref().is_none_or(|it| it.contains(id)));
                let items = items.collect();
                (self.asking, self.answer) = (None, None);
                Ok(Some(items))
            }
            // Jira answers those, as a query.
            Err(_) => {
                let jql = write(&self.view.filter.to_query());
                self.answer(&jql, cx)
            }
        }
    }

    /// What a query finds, here or in Jira. It can't leave the space, or the spaces of the board.
    fn answer(&mut self, jql: &str, cx: &mut Context<Self>) -> Result<Option<HashSet<u64>>, ()> {
        let query = match parse(jql) {
            // The list has its own order.
            Ok(query) => Query {
                clause: query.clause,
                order: Vec::new(),
            },
            Err(error) => {
                self.trouble = Some(("Jirst can't read this query", error.message.into()));
                return Err(());
            }
        };
        if query.clause.is_none() {
            (self.asking, self.answer) = (None, None);
            return Ok(None);
        }
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return Err(());
        };
        let part = match query.bind(names, index, Utc::now()) {
            Ok(bound) => {
                let items = index.iter().filter(|it| bound.matches(it));
                let ids = items.map(|it| it.id).collect();
                (self.asking, self.answer) = (None, None);
                return Ok(Some(ids));
            }
            Err(not_local) => not_local.part,
        };
        let limited = format!("{}({})", self.limit(), write(&query));
        if let Some(answer) = self.answer.as_ref().filter(|it| it.jql == limited) {
            return match &answer.ids {
                Ok(ids) => Ok(Some(ids.clone())),
                Err(why) => {
                    self.trouble = Some(("Jira doesn't accept this query", why.clone()));
                    Err(())
                }
            };
        }
        if self.asking.as_ref().is_none_or(|(jql, _)| *jql != limited) {
            self.ask(limited, part, cx);
        }
        Err(())
    }

    fn ask(&mut self, jql: String, part: String, cx: &mut Context<Self>) {
        let area = self.area.downgrade();
        let is_offline = self.area.read(cx).is_offline();
        let questions = area.questions(cx).filter(|_| !is_offline);
        let (Some(questions), Ok(query)) = (questions, parse(&jql)) else {
            self.asking = None;
            self.trouble = Some((OFFLINE, OFFLINE_MORE.into()));
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let asked = jql.clone();
        let answering = cx.background_spawn(async move {
            let go_on = |_: &_| !stopped.load(std::sync::atomic::Ordering::Relaxed);
            ask_jira(&*questions, &query, "", |_| true, Utc::now(), go_on)
        });
        let task = cx.spawn(async move |this, cx| {
            let answer = answering.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                let (ids, failed) = match answer {
                    Ok(results) => (Ok(results.ids.into_iter().collect()), results.failed),
                    Err(ApiError::Offline) => {
                        this.trouble = Some((OFFLINE, OFFLINE_MORE.into()));
                        return cx.notify();
                    }
                    Err(error) => (Err(why(&error).into()), false),
                };
                this.answer = Some(Answer {
                    jql,
                    ids,
                    part,
                    at: Utc::now(),
                    failed,
                });
                this.refresh(cx);
            });
        });
        self.asking = Some((asked, Asking::new(stop, task)));
    }

    /// The rows as they should be now. `None` while nothing can say that.
    fn compute(&mut self, cx: &mut Context<Self>) -> Option<rows::Rows> {
        let matches = self.matches(cx);
        if !self.read_time(cx) {
            return None;
        }
        let matches = self.narrow(matches.ok()?, cx)?;
        if let Some(time) = &mut self.time {
            let is_match = |id: &&u64| matches.as_ref().is_none_or(|it| it.contains(*id));
            time.parentless = time.work.parentless.iter().filter(is_match).count();
        }
        let area = self.area.read(cx);
        let (index, names) = (area.index()?, area.names()?);
        let mut view = self.view.rows.clone();
        // Those someone asked for all show.
        view.hide_done &= self.only.is_none();
        let scope = self.scope(cx);
        let mut rows = rows::rows(&scope, matches.as_ref(), &view, false, index, names);
        if let Some(time) = &self.time {
            // A closed row stands for the links of what would be below it.
            let mut below = HashSet::new();
            if !view.closed.is_empty() {
                let open = RowsView {
                    closed: Vec::new(),
                    ..view.clone()
                };
                let all = rows::rows(&scope, matches.as_ref(), &open, false, index, names);
                below = items_in(&all.rows);
            }
            let chart = time.chart.clone();
            chart.update(cx, |chart, cx| chart.set_below(below, cx));
        }
        let index = self.area.read(cx).index()?;
        name_groups(&mut rows.rows, view.group.as_deref(), index);
        Some(rows)
    }

    /// Shows the rows as they should be now.
    /// With `JIRST_TIMING=1`, prints how long that took.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let started = std::env::var_os("JIRST_TIMING").map(|_| std::time::Instant::now());
        let Some(rows) = self.compute(cx) else {
            return self.table.update(cx, |table, cx| table.set_old(true, cx));
        };
        (self.news, self.wanted) = (None, false);
        (self.total, self.done_hidden) = (rows.total, rows.done_hidden);
        self.shown = rows.rows;
        self.show_rows(cx);
        if let Some(started) = started {
            println!("list: {} ms", started.elapsed().as_millis());
        }
    }

    /// Puts the rows in the table, with the ways to make work items.
    fn show_rows(&mut self, cx: &mut Context<Self>) {
        let rows = rows::Rows {
            rows: self.shown.clone(),
            total: self.total,
            done_hidden: self.done_hidden,
        };
        let adding = self.adding.as_ref();
        let tree = Tree {
            adding: adding.map(|(at, row)| (at.clone(), row.clone().into())),
            fits: Some(self.fits(cx)),
            ..self.ways_to_create(cx)
        };
        self.table.update(cx, |table, cx| {
            table.set_old(false, cx);
            table.show_rows(rows, tree, cx);
        });
        cx.notify();
    }

    /// Takes in what sync or an edit changed. The rows stay where they are.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let (version, is_offline) = (area.version(), area.is_offline());
        let is_back = std::mem::replace(&mut self.was_offline, is_offline) && !is_offline;
        if is_back && self.trouble.is_some() {
            self.refresh(cx);
        }
        let area = self.area.read(cx);
        let Some(names) = area.names().filter(|_| area.index().is_some()) else {
            return;
        };
        let is_stale = self.time.as_ref().is_some_and(|time| time.is_stale);
        if self.version == version && !is_stale {
            return;
        }
        let had_trouble = self.trouble.is_some();
        let (is_first, is_copying) = (self.version == 0, area.is_copying());
        self.version = version;
        if self.view.columns.is_empty() {
            let category = names.category_field().filter(|_| self.is_business);
            self.view.columns = usual(category);
        }
        if let Some(store) = self.copy.store.borrow().as_ref()
            && let Ok(fields) = store.references(RefKind::Field)
        {
            self.fields = fields;
        }
        self.show_columns(cx);
        self.show_formats(cx);
        self.table.update(cx, |table, cx| table.news(cx));
        if is_first {
            self.show_controls(window, cx);
            let now = self.view.to_save();
            self.views.update(cx, |views, cx| views.set_now(now, cx));
        }
        if is_first || is_copying || self.wanted || had_trouble {
            return self.refresh(cx);
        }
        let Some(rows) = self.compute(cx) else {
            return cx.notify();
        };
        // The same ones, but what someone can create can be new.
        self.show_rows(cx);
        self.news = (rows.rows != self.shown).then(|| {
            let (was, now) = (items_in(&self.shown), items_in(&rows.rows));
            (now.difference(&was).count(), was.difference(&now).count())
        });
        cx.notify();
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        for row in &mut self.shown {
            if let Row::Item { id: it, .. } = row
                && *it == was
            {
                *it = id;
            }
        }
        with_real_id(&mut self.view, was, id);
        self.views
            .update(cx, |views, cx| views.is_real(was, id, cx));
        if let Some((_, only)) = &mut self.only {
            for it in only.iter_mut().filter(|it| **it == was) {
                *it = id;
            }
        }
        match &mut self.adding {
            Some((NewAt::Below { parent, .. }, _)) if *parent == was => *parent = id,
            Some((NewAt::After { item, parent, .. }, _)) => {
                for it in std::iter::once(item).chain(parent).filter(|it| **it == was) {
                    *it = id;
                }
            }
            _ => {}
        }
        if let Some(time) = &self.time {
            time.chart
                .update(cx, |chart, cx| chart.is_real(was, id, cx));
        }
        self.table
            .update(cx, |table, cx| table.is_real(was, id, cx));
    }

    /// Instead of the table.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_filtered = self.is_filtered();
        let mut button = None;
        let (title, text): (_, SharedString) = match &self.trouble {
            Some((title, text)) => (*title, text.clone()),
            None if self.version == 0 || self.asking.is_some() || !self.shown.is_empty() => {
                return None;
            }
            None if is_filtered => ("No work items match", "Try a wider search.".into()),
            None if self.done_hidden > 0 => (
                "Everything here is finished",
                "Finished items are hidden.".into(),
            ),
            None if self.area.read(cx).is_copying() => (
                "No work items yet",
                "They come in while Jirst copies the site.".into(),
            ),
            None if self.time.is_some() => {
                let (title, text, more) = self.empty_time(cx)?;
                button = more;
                (title, text.into())
            }
            // The table has a way to make the first one.
            None if self.may_create(cx) => return None,
            None => ("No work items yet", "This space is empty.".into()),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        let clear = is_filtered.then(|| {
            let clear = Button::new("clear-filters").label("Clear filters");
            clear.on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
        });
        let empty = Empty::new().header(header);
        let empty = empty.when_some(clear.or(button), |empty, clear| {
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

    fn is_filtered(&self) -> bool {
        if self.only.is_some() {
            return false;
        }
        if !self.view.custom.is_empty() {
            return true;
        }
        match &self.view.jql {
            Some(jql) => !jql.trim().is_empty(),
            None => {
                let filter = &self.view.filter;
                !filter.fields.is_empty() || !filter.text.trim().is_empty()
            }
        }
    }
}

/// Gives groups the name that people see: that of work without a value, and of a parent.
pub(crate) fn name_groups(rows: &mut [Row], field: Option<&str>, index: &Index) {
    let field = field.unwrap_or_default();
    for row in rows {
        if let Row::Group { name, value, .. } = row {
            *name = match value {
                None => match empty_name(field) {
                    "Empty" => "None".into(),
                    name => name.into(),
                },
                // The key alone says little.
                Some(value) if field == "parent" => {
                    let parent = value.id.parse().ok().and_then(|id| index.item(id));
                    let text = |it| format!("{} {}", value.name, crate::board::card::summary(it));
                    parent.map_or_else(|| value.name.clone(), |it| text(it).into())
                }
                Some(_) => continue,
            };
        }
    }
}

fn saved(copy: &LocalCopy, setting: &str) -> Option<ListView> {
    let store = copy.store.borrow();
    let saved = store.as_ref()?.setting(setting).ok().flatten()?;
    serde_json::from_str(&saved).ok()
}

fn in_space(item: &jirst_core::facts::Facts, space: &str) -> bool {
    item.first("project").is_some_and(|it| *it.id == *space)
}

fn items_in(rows: &[Row]) -> HashSet<u64> {
    let items = rows.iter().filter_map(|row| match row {
        Row::Item { id, .. } => Some(*id),
        _ => None,
    });
    items.collect()
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area.read(cx);
        let is_stale = self.time.as_ref().is_some_and(|time| time.is_stale);
        if is_stale || area.version() != self.version || area.is_offline() != self.was_offline {
            cx.defer_in(window, |this, window, cx| this.follow(window, cx));
        }
        let content = match self.nothing(cx) {
            Some(nothing) => nothing,
            None => match self.chart() {
                Some(chart) => chart.clone().into_any_element(),
                None => self.table.clone().into_any_element(),
            },
        };
        let is_covered = self.is_covered();
        let content = (!is_covered).then(|| div().flex_1().min_w_0().h_full().child(content));
        let panel = self.format_panel(window, cx);
        let (room, this) = (self.room.clone(), cx.weak_entity());
        let notes = notes_below(self.notes(cx), cx);
        let (id, label) = match self.time {
            Some(_) => ("timeline", "Timeline"),
            None => ("list", "List"),
        };
        v_flex()
            .id(id)
            .aria_label(label)
            .size_full()
            .bg(cx.roles().page)
            .children(self.search_line(cx))
            .child(self.count_line(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .on_prepaint(move |bounds, _, cx| {
                        let now = bounds.size.width;
                        if room.replace(now) != now {
                            let this = this.clone();
                            cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                        }
                    })
                    .children(content)
                    .children(panel),
            )
            .children(notes.map(|notes| div().pt_2().child(notes)))
            .test_support()
    }
}
