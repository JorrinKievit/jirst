//! A dashboard with its gadgets, in the places that they have in Jira.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    env,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc, Weekday};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, IntoElement, Pixels, Render, Role, ScrollHandle,
    SharedString, StyleRefinement, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, cached_unless_a11y},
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
    api::ApiError,
    dashboards::{Content, Dashboard, Filled, Gadget, GadgetKind, Here, Problem, Setup, fill},
    jql::{Names, Query, parse},
    query::{AnsweredBy, Results, ask_jira, for_jira, is_history},
    reports::Days,
    session::Session,
    store::{Store, StoreError},
    sync::SyncEvent,
};
use serde::{Deserialize, Serialize};

use super::{
    Known,
    gadget::{GadgetFrame, HEAD, scroll_to},
    list::star,
};
use crate::{
    board::BoardArea,
    edit::why,
    screens::Screen,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::name,
};

/// The setting with the [`Look`] of a dashboard, by its id.
const LOOK: &str = "app.dashboard_look.";
/// Below this, all gadgets are in one column.
const ONE_COLUMN: Pixels = px(900.);
/// Between gadgets, and around them.
const GAP: Pixels = px(16.);
/// How long an answer of Jira counts as new.
const FRESH: TimeDelta = TimeDelta::minutes(5);
const EVERY_MINUTE: Duration = Duration::from_secs(60);
/// After this, an empty gadget says that it is busy.
const SLOW: Duration = Duration::from_millis(400);

/// How this person left the dashboard on this computer, by the ids of the gadgets.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    folded: BTreeSet<u64>,
    /// The ones that show a table in place of their chart.
    tables: BTreeSet<u64>,
    /// How high the content was. The gadget is as high the next time the dashboard opens.
    heights: BTreeMap<u64, f32>,
}

/// A query that only Jira can answer.
struct ToAsk {
    /// How the store and `refused` know it.
    jql: String,
    query: Query,
    /// The piece that Jirst can't.
    part: String,
    /// "All work" has every page of the last answer, so the next one can't have less.
    has_all: bool,
}

/// From the thread that works out what gadgets show.
enum Got {
    Known(Arc<Known>),
    /// With the setup that it answers.
    Content(u64, Box<(Setup, Content)>),
    Failed(String),
    Ask(Vec<ToAsk>),
}

type Job = (u64, &'static GadgetKind, Setup);

/// What another page of the same dashboard goes on with.
#[derive(Clone, Default)]
pub struct Answers {
    /// The queries that Jira refused, with its reasons.
    refused: HashMap<String, String>,
    /// When it was asked about each.
    asked: HashMap<String, DateTime<Utc>>,
    /// The sprints that someone chose, by gadget.
    sprints: HashMap<u64, u64>,
}

pub struct DashboardPage {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    session: Session,
    id: String,
    /// `None` when it is gone.
    about: Option<Dashboard>,
    is_starred: bool,
    /// In reading order. `None` when it wasn't opened before.
    gadgets: Option<Vec<Entity<GadgetFrame>>>,
    look: Look,
    known: Option<Arc<Known>>,
    /// What [`BoardArea::version`] was when the gadgets were filled last.
    version: Option<u64>,
    is_filling: bool,
    /// Something changed while it was filling.
    fills_again: bool,
    /// Why the local copy can't be read.
    unreadable: Option<SharedString>,
    was_offline: bool,
    /// A minute went by.
    is_due: bool,
    /// What Jira said about the queries that it refused.
    refused: HashMap<String, String>,
    is_asking: bool,
    /// When Jira was asked last, whatever the store kept of that.
    asked: HashMap<String, DateTime<Utc>>,
    /// Those of `asked` without an answer yet.
    waiting: HashSet<String>,
    /// It is open for so long that someone wonders about an empty gadget.
    is_slow: bool,
    /// With `JIRST_TIMING=1`, until everything is filled.
    opened: Option<Instant>,
    width: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    _filling: Task<()>,
    _asking: Task<()>,
    _slow: Task<()>,
    _ticking: Task<()>,
    _listening: Subscription,
}

impl DashboardPage {
    pub fn new(
        shell: &Shell,
        id: String,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<DashboardPage> {
        let (this, area) = (cx.weak_entity(), shell.board_area.clone());
        let (copy, session) = (shell.copy.clone(), shell.session().clone());
        cx.new(|cx| {
            // It looks at what changed when it is drawn, so a hidden one does nothing.
            let listening = cx.observe(&area, |_, _, cx| cx.notify());
            let ticking = cx.spawn(async move |this: WeakEntity<Self>, cx| {
                loop {
                    cx.background_executor().timer(EVERY_MINUTE).await;
                    let tick = |this: &mut Self, cx: &mut Context<Self>| {
                        this.is_due = true;
                        cx.notify();
                    };
                    if this.update(cx, tick).is_err() {
                        return;
                    }
                }
            });
            let look = copy.store.borrow().as_ref().and_then(|store| {
                let look = store.setting(&format!("{LOOK}{id}")).ok()??;
                serde_json::from_str(&look).ok()
            });
            let mut page = DashboardPage {
                shell: this,
                area,
                copy,
                session,
                id,
                about: None,
                is_starred: false,
                gadgets: None,
                look: look.unwrap_or_default(),
                known: None,
                version: None,
                is_filling: false,
                fills_again: false,
                unreadable: None,
                was_offline: false,
                is_due: false,
                refused: HashMap::new(),
                is_asking: false,
                asked: HashMap::new(),
                waiting: HashSet::new(),
                is_slow: false,
                opened: None,
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(
                    window.viewport_size().width - shell.sidebar_width(cx),
                )),
                scroll: ScrollHandle::new(),
                _filling: Task::ready(()),
                _asking: Task::ready(()),
                _slow: Task::ready(()),
                _ticking: ticking,
                _listening: listening,
            };
            page.read(window, cx);
            page
        })
    }

    /// Has it ready for a wallboard, where nothing is folded.
    pub fn put_on_wall(&mut self, cx: &mut Context<Self>) {
        self.look.folded.clear();
        for frame in self.frames() {
            frame.update(cx, |frame, _| frame.is_folded = false);
        }
        self.opened(cx);
    }

    /// Whether something changed since the gadgets were filled last.
    fn is_behind(&self, cx: &App) -> bool {
        let area = self.area.read(cx);
        let is_other = self.version != Some(area.version()) && area.index().is_some();
        is_other || self.is_due || self.was_offline != area.is_offline()
    }

    /// For a page that isn't drawn itself.
    pub fn stay_fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_behind(cx) {
            self.follow(window, cx);
        }
    }

    /// For another page of this dashboard, so it doesn't ask Jira the same again.
    pub fn answers(&self, cx: &App) -> Answers {
        let mut asked = self.asked.clone();
        // An answer that is on its way goes nowhere without this page.
        asked.retain(|jql, _| !self.waiting.contains(jql));
        let frames = self.frames().into_iter();
        let sprints = frames.filter_map(|frame| {
            let frame = frame.read(cx);
            Some((frame.gadget.id, frame.sprint?))
        });
        Answers {
            refused: self.refused.clone(),
            asked,
            sprints: sprints.collect(),
        }
    }

    pub fn with_answers(&mut self, answers: Answers, cx: &mut App) {
        (self.refused, self.asked) = (answers.refused, answers.asked);
        for frame in self.frames() {
            let sprint = answers.sprints.get(&frame.read(cx).gadget.id).copied();
            frame.update(cx, |frame, _| frame.sprint = sprint);
            // It can be working on this without the sprint already.
            self.is_due |= sprint.is_some();
        }
    }

    /// Whether every gadget has what it shows. `None` when that won't come.
    pub fn is_ready(&self, cx: &App) -> Option<bool> {
        if self.about.is_none() || self.unreadable.is_some() {
            return None;
        }
        let Some(gadgets) = &self.gadgets else {
            return (!self.area.read(cx).is_offline()).then_some(false);
        };
        if gadgets.is_empty() {
            return None;
        }
        let is_filled = |it: &Entity<GadgetFrame>| it.read(cx).is_filled();
        Some(gadgets.iter().all(is_filled))
    }

    pub fn has_gadgets(&self) -> bool {
        self.gadgets.as_ref().is_some_and(|all| !all.is_empty())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> Option<SharedString> {
        Some(self.about.as_ref()?.name.clone().into())
    }

    /// Someone goes to this dashboard, maybe again.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.opened = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        for frame in self.frames() {
            let height = self.look.heights.get(&frame.read(cx).gadget.id).copied();
            if let Some(height) = height {
                frame.update(cx, |frame, _| frame.height = px(height));
            }
        }
        (self.is_due, self.is_slow) = (true, false);
        self._slow = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |this, cx| {
                this.is_slow = true;
                for frame in this.frames() {
                    frame.update(cx, |frame, cx| frame.is_slow(cx));
                }
            });
        });
        cx.notify();
    }

    pub fn on_sync(&mut self, event: &SyncEvent, cx: &mut Context<Self>) {
        match event {
            // Names can be different too.
            SyncEvent::ReferencesChanged | SyncEvent::DashboardChanged { id: None } => {
                self.is_due = true;
            }
            SyncEvent::DashboardChanged { id: Some(id) } if *id == self.id => {}
            SyncEvent::BoardChanged { .. } | SyncEvent::HistoryChanged { .. } => {}
            _ => return,
        }
        self.version = None;
        cx.notify();
    }

    pub fn frames(&self) -> Vec<Entity<GadgetFrame>> {
        self.gadgets.clone().unwrap_or_default()
    }

    fn frame(&self, id: u64, cx: &App) -> Option<Entity<GadgetFrame>> {
        let mut all = self.gadgets.iter().flatten();
        all.find(|it| it.read(cx).gadget.id == id).cloned()
    }

    /// Reads which gadgets there are. Those that stay keep what they show.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = || -> Result<_, StoreError> {
            let store = self.copy.store.borrow();
            let Some(store) = store.as_ref() else {
                return Ok(None);
            };
            let about = store.dashboards()?.into_iter().find(|it| it.id == self.id);
            let is_starred = store.starred_dashboards()?.contains(&self.id);
            let names;
            let names = match self.area.read(cx).names() {
                Some(names) => names,
                // Right after the start.
                None => {
                    names = Names::load(store, &self.session.account.account_id)?;
                    &names
                }
            };
            Ok(Some((about, is_starred, store.gadgets(&self.id, names)?)))
        };
        let (about, is_starred, gadgets) = match read() {
            Ok(Some(found)) => found,
            // The local copy was closed.
            Ok(None) => return,
            Err(error) => {
                self.unreadable = Some(error.to_string().into());
                return cx.notify();
            }
        };
        self.unreadable = None;
        (self.about, self.is_starred) = (about, is_starred);
        self.gadgets = gadgets.map(|all| {
            let frames = all.into_iter().map(|it| self.keep(it, window, cx));
            frames.collect()
        });
        cx.notify();
    }

    fn keep(
        &self,
        gadget: Gadget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<GadgetFrame> {
        let url = self.about.as_ref().map(|it| it.url.clone());
        let url = SharedString::from(url.unwrap_or_default());
        if let Some(frame) = self.frame(gadget.id, cx)
            && frame.read(cx).gadget.kind == gadget.kind
        {
            frame.update(cx, |frame, cx| {
                frame.set_gadget(gadget, cx);
                frame.set_url(url, cx);
            });
            return frame;
        }
        let (page, shell) = (cx.weak_entity(), self.shell.clone());
        let height = self.look.heights.get(&gadget.id).map(|it| px(*it));
        let (is_folded, is_slow) = (self.look.folded.contains(&gadget.id), self.is_slow);
        let as_table = self.look.tables.contains(&gadget.id);
        cx.new(|cx| {
            let mut frame = GadgetFrame::new(page, shell, gadget, url, height, window, cx);
            frame.is_folded = is_folded;
            frame.as_table = as_table;
            if is_slow {
                frame.is_slow(cx);
            }
            frame
        })
    }

    /// Brings everything up to date, just before it is drawn.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let (version, is_offline) = (area.version(), area.is_offline());
        if self.was_offline != is_offline {
            self.was_offline = is_offline;
            self.is_due = true;
            // What didn't work can work now.
            self.asked.clear();
        }
        for frame in self.frames() {
            frame.update(cx, |frame, cx| frame.set_offline(is_offline, cx));
        }
        let is_due = std::mem::take(&mut self.is_due);
        if self.version == Some(version) && !is_due {
            return;
        }
        self.version = Some(version);
        self.read(window, cx);
        if is_due {
            for frame in self.frames() {
                frame.update(cx, |frame, cx| frame.draw_again(cx));
            }
        }
        self.fill(cx);
    }

    /// Works out what the gadgets show, away from the screen. Each shows as soon as it is there.
    pub fn fill(&mut self, cx: &mut Context<Self>) {
        if self.is_filling {
            self.fills_again = true;
            return;
        }
        // It comes back when that is read.
        let Some(index) = self.area.read(cx).index().cloned() else {
            self.version = None;
            return;
        };
        let jobs = self.frames().into_iter().filter_map(|frame| {
            let frame = frame.read(cx);
            let jirst_core::dashboards::Kind::Known(kind) = &frame.gadget.kind else {
                return None;
            };
            Some((frame.gadget.id, *kind, frame.asks()?))
        });
        let jobs: Vec<Job> = jobs.collect();
        if jobs.is_empty() {
            return;
        }
        self.is_filling = true;
        let (session, copy) = (self.session.clone(), self.copy.reader());
        let refused = self.refused.clone();
        let (sender, results) = async_channel::unbounded();
        cx.background_spawn(async move {
            let work = || -> Result<(), StoreError> {
                let store = Store::open(&session.db_path, &session.db_key)?;
                let names = Names::load(&store, &session.account.account_id)?;
                let known = Arc::new(Known { index, names });
                // Sending fails when nobody looks any more.
                let _ = sender.try_send(Got::Known(known.clone()));
                let days = Days {
                    zone: known.names.zone(),
                    // As in reports, until someone can choose them for a gadget.
                    off: vec![Weekday::Sat, Weekday::Sun],
                };
                let here = Here {
                    store: &store,
                    index: &known.index,
                    names: &known.names,
                    days: &days,
                    now: Utc::now(),
                    refused: &refused,
                };
                let mut asks = Vec::new();
                for (id, kind, setup) in &jobs {
                    let content = fill(kind, setup, here)?;
                    asks.extend(to_ask(&content, &here));
                    if sender
                        .try_send(Got::Content(*id, Box::new((setup.clone(), content))))
                        .is_err()
                    {
                        return Ok(());
                    }
                }
                let _ = sender.try_send(Got::Ask(asks));
                Ok(())
            };
            if let Some(Err(error)) = copy.read(work) {
                let _ = sender.try_send(Got::Failed(error.to_string()));
            }
        })
        .detach();
        self._filling = cx.spawn(async move |this, cx| {
            while let Ok(got) = results.recv().await {
                if this.update(cx, |this, cx| this.take(got, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.is_filling = false;
                if let Some(opened) = this.opened.take() {
                    println!("dashboard: {} ms", opened.elapsed().as_millis());
                }
                if std::mem::take(&mut this.fills_again) {
                    this.fill(cx);
                }
            });
        });
    }

    fn take(&mut self, got: Got, cx: &mut Context<Self>) {
        match got {
            Got::Known(known) => self.known = Some(known),
            Got::Content(id, answer) => {
                let (setup, content) = *answer;
                // Someone can have changed it by now, and then it is filled again.
                let frame = self.frame(id, cx);
                let frame = frame.filter(|it| it.read(cx).setup().as_ref() == Some(&setup));
                if let Some((frame, known)) = frame.zip(self.known.clone()) {
                    frame.update(cx, |frame, cx| frame.show(content, known, cx));
                }
            }
            Got::Failed(why) => {
                self.unreadable = Some(why.into());
                cx.notify();
            }
            Got::Ask(asks) => self.ask(asks, cx),
        }
    }

    /// Has Jira answer what Jirst can't, one after the other. The gadgets are filled after each.
    fn ask(&mut self, mut asks: Vec<ToAsk>, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        if self.is_asking || area.is_offline() {
            return;
        }
        let shell = self.shell.upgrade();
        let questions = shell.and_then(|it| it.read(cx).editing.questions.clone());
        let Some(questions) = questions else { return };
        let now = Utc::now();
        // ponytail: the store keeps 50 answers for all screens together. A dashboard with more of
        // these queries loses some, and asks for them again only after this time.
        self.asked.retain(|_, at| now - *at < FRESH);
        asks.retain(|it| match self.asked.contains_key(&it.jql) {
            true => false,
            false => self.asked.insert(it.jql.clone(), now).is_none(),
        });
        if asks.is_empty() {
            return;
        }
        let here: HashSet<u64> = area
            .index()
            .into_iter()
            .flat_map(|it| it.iter())
            .map(|it| it.id)
            .collect();
        self.waiting = asks.iter().map(|it| it.jql.clone()).collect();
        self.is_asking = true;
        let (sender, answers) = async_channel::unbounded();
        cx.background_spawn(async move {
            let mut is_offline = false;
            for ask in asks {
                let is_here = |id| here.contains(&id);
                // A gadget shows a few of them. "All work" can get the rest.
                let more = |_: &_| ask.has_all;
                let now = Utc::now();
                let answer = match is_offline {
                    // The rest would only wait for the same.
                    true => Err(ApiError::Offline),
                    false => ask_jira(&*questions, &ask.query, &ask.part, is_here, now, more),
                };
                is_offline = matches!(answer, Err(ApiError::Offline));
                if sender.try_send((ask.jql, answer)).is_err() {
                    return;
                }
            }
        })
        .detach();
        self._asking = cx.spawn(async move |this, cx| {
            while let Ok((jql, answer)) = answers.recv().await {
                let take = |this: &mut Self, cx: &mut Context<Self>| {
                    this.take_answer(jql, answer, cx);
                };
                if this.update(cx, take).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.is_asking = false;
                // There can be others by now.
                this.fill(cx);
            });
        });
    }

    fn take_answer(
        &mut self,
        jql: String,
        answer: Result<Results, ApiError>,
        cx: &mut Context<Self>,
    ) {
        self.waiting.remove(&jql);
        match answer {
            Ok(results) => {
                self.refused.remove(&jql);
                if let Some(store) = self.copy.store.borrow_mut().as_mut() {
                    // Without it, it is asked again later.
                    let _ = store.save_answer(&jql, &results);
                }
            }
            // These can go better in a minute.
            Err(ApiError::Offline | ApiError::SlowDown { .. } | ApiError::SignIn) => {
                let at = Utc::now() - FRESH + TimeDelta::minutes(1);
                self.asked.insert(jql, at);
                return;
            }
            Err(error) => {
                self.refused.insert(jql, why(&error));
            }
        }
        self.fill(cx);
    }

    pub fn flip_table(&mut self, id: u64, cx: &mut Context<Self>) {
        let as_table = !self.look.tables.remove(&id);
        if as_table {
            self.look.tables.insert(id);
        }
        if let Some(frame) = self.frame(id, cx) {
            frame.update(cx, |frame, cx| {
                frame.as_table = as_table;
                cx.notify();
            });
        }
        self.save();
    }

    pub fn fold(&mut self, id: u64, cx: &mut Context<Self>) {
        let is_folded = !self.look.folded.remove(&id);
        if is_folded {
            self.look.folded.insert(id);
        }
        if let Some(frame) = self.frame(id, cx) {
            frame.update(cx, |frame, cx| {
                frame.is_folded = is_folded;
                cx.notify();
            });
        }
        self.save();
        if !is_folded {
            // It wasn't kept up to date.
            self.fill(cx);
        }
        cx.notify();
    }

    /// Remembers how high a gadget wants to be. It gets that the next time, because now
    /// everything below it would move.
    pub fn measured(&mut self, id: u64, cx: &mut Context<Self>) {
        let wanted = self.frame(id, cx).and_then(|it| it.read(cx).wanted());
        let Some(wanted) = wanted.map(|it| f32::from(it).round()) else {
            return;
        };
        if self.look.heights.insert(id, wanted) != Some(wanted) {
            self.save();
        }
    }

    /// Without it, only the next time looks different.
    fn save(&self) {
        if let (Some(store), Ok(look)) = (
            self.copy.store.borrow_mut().as_mut(),
            serde_json::to_string(&self.look),
        ) {
            let _ = store.set_setting(&format!("{LOOK}{}", self.id), &look);
        }
    }

    /// Where each gadget is, in reading order, and how high they are together.
    fn places(&self, cx: &App) -> (Vec<Bounds<Pixels>>, Pixels) {
        let width = self.width.get();
        let all = self.gadgets.iter().flatten().map(|it| it.read(cx));
        // As many columns as they use, and at least two.
        let used = all.clone().map(|it| usize::from(it.gadget.column) + 1);
        let columns = match width < ONE_COLUMN {
            true => 1,
            false => used.max().unwrap_or(1).max(2),
        };
        let room = width - GAP * (columns + 1) as f32;
        let each = (room / columns as f32).floor().max(px(0.));
        let mut ends = vec![GAP; columns];
        let places = all.map(|frame| {
            let column = usize::from(frame.gadget.column).min(columns - 1);
            let height = match frame.is_folded {
                true => HEAD,
                false => frame.height,
            };
            let left = GAP + (each + GAP) * column as f32;
            let at = point(left, ends[column]);
            ends[column] += height + GAP;
            Bounds::new(at, gpui_kit::size(each, height))
        });
        let places = places.collect();
        (places, ends.into_iter().fold(px(0.), Pixels::max))
    }

    /// Brings a gadget into view, when the keyboard goes there.
    pub fn reveal(&mut self, id: u64, cx: &mut Context<Self>) {
        let mut all = self.gadgets.iter().flatten();
        let Some(at) = all.position(|it| it.read(cx).gadget.id == id) else {
            return;
        };
        let place = self.places(cx).0[at];
        let (view, offset) = (self.scroll.bounds().size.height, self.scroll.offset());
        let top = -offset.y;
        let to = match place {
            // Its title counts most when it is higher than the window.
            it if it.top() - GAP < top || it.size.height + GAP * 2. > view => it.top() - GAP,
            it if it.bottom() + GAP > top + view => it.bottom() + GAP - view,
            _ => return,
        };
        let to = (-to).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(offset.x, to));
        cx.notify();
    }

    pub fn scrolled(&self) -> Pixels {
        self.scroll.offset().y
    }

    /// Scrolls to something in a gadget, that was there when the page was scrolled this far.
    pub fn show_place(&mut self, at: Bounds<Pixels>, was: Pixels, cx: &mut Context<Self>) {
        let moved = point(at.left(), at.top() + self.scrolled() - was);
        let at = Bounds::new(moved, at.size);
        if scroll_to(&self.scroll, at) != px(0.) {
            cx.notify();
        }
    }

    fn go(&self, to: Screen, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // It draws this page, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
        });
    }

    fn flip_star(&mut self, cx: &mut Context<Self>) {
        let on = !self.is_starred;
        if let Some(store) = self.copy.store.borrow_mut().as_mut()
            && store.star_dashboard(&self.id, on).is_ok()
        {
            self.is_starred = on;
        }
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some(list) = shell.screens.dashboard_list() {
                    list.update(cx, |list, cx| list.read(cx));
                }
            });
        });
        cx.notify();
    }

    fn bar(&self, about: &Dashboard, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let back = Button::new("to-dashboards")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("Dashboards")
            .on_click(cx.listener(|this, _, window, cx| {
                this.go(Screen::Dashboards, window, cx);
            }));
        let star = star("star-dashboard".into(), &about.name, self.is_starred, cx)
            .on_click(cx.listener(|this, _, _, cx| this.flip_star(cx)));
        let url = about.url.clone();
        let browser = Button::new("dashboard-in-browser")
            .ghost()
            .small()
            .icon(Icon::new(IconName::ExternalLink).text_color(cx.roles().text_muted))
            .accessibility_label("Open in browser")
            .tooltip("Open in browser")
            .on_click(move |_, _, cx| cx.open_url(&url));
        let wallboard = Button::new("view-as-wallboard")
            .ghost()
            .small()
            .icon(Icon::new(IconName::Presentation).text_color(cx.roles().text_muted))
            .accessibility_label("View as wallboard")
            .tooltip("View as wallboard")
            .on_click(cx.listener(|this, _, window, cx| {
                let (shell, id) = (this.shell.clone(), this.id.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |it, cx| it.start_wallboard(vec![id], window, cx));
                });
            }));
        let text = about.description.replace('\n', " ");
        h_flex()
            .flex_shrink_0()
            .h_8()
            .px_4()
            .gap_2()
            .text_sm()
            .child(div().ml(px(-8.)).child(back))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.roles().text_muted)
                    .child(name("description", text)),
            )
            .child(star)
            .child(wallboard)
            .child(browser)
    }

    /// Why there are no gadgets.
    pub fn why_nothing(&self, cx: &App) -> Option<(&'static str, SharedString)> {
        let is_offline = self.area.read(cx).is_offline();
        Some(match (&self.unreadable, &self.about) {
            (Some(why), _) => ("The local copy can't be read", why.clone()),
            (_, None) => (
                "This dashboard is gone",
                "Someone deleted it, or stopped sharing it with you.".into(),
            ),
            _ => match &self.gadgets {
                None if is_offline => (
                    "Jirst hasn't opened this dashboard before",
                    "It needs a connection once.".into(),
                ),
                None => (
                    "Getting this dashboard from Jira",
                    "Its gadgets show up here in a moment.".into(),
                ),
                Some(all) if all.is_empty() => (
                    "No gadgets on this dashboard yet",
                    "Add some in the browser, and they show up here.".into(),
                ),
                Some(_) => return None,
            },
        })
    }

    /// Instead of the gadgets.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, text) = self.why_nothing(cx)?;
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        let back = self.about.is_none().then(|| {
            let back = Button::new("all-dashboards").label("Show all dashboards");
            back.on_click(cx.listener(|this, _, window, cx| {
                this.go(Screen::Dashboards, window, cx);
            }))
        });
        let empty = Empty::new().header(header);
        let empty = empty.when_some(back, |empty, back| {
            empty.content(EmptyContent::new().child(back))
        });
        let nothing = div()
            .id("no-gadgets")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .size_full()
            .child(empty)
            .test_support();
        Some(nothing.into_any_element())
    }

    fn drawn(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (places, height) = self.places(cx);
        // What is on the screen, and a screen above and below it.
        let near = window.viewport_size().height;
        let top = -self.scroll.offset().y;
        let near = (top - near)..(top + near * 2.);
        let is_near = |at: &Bounds<Pixels>| at.top() < near.end && at.bottom() > near.start;
        let is_near: Vec<bool> = places.iter().map(is_near).collect();
        // Those before and after them too, because Tab goes there.
        let is_near =
            |at: usize| (at.saturating_sub(1)..=at + 1).any(|at| is_near.get(at) == Some(&true));
        let frames = self.frames().into_iter().zip(places).enumerate();
        let frames = frames.filter(|(at, _)| is_near(*at)).map(|(_, it)| it);
        let frames = frames.map(|(frame, at)| {
            frame.update(cx, |frame, cx| frame.fits(at.size.width, cx));
            // A gadget where nothing changed isn't drawn again.
            let frame =
                cached_unless_a11y(frame.into(), StyleRefinement::default().size_full(), window);
            div()
                .absolute()
                .left(at.left())
                .top(at.top())
                .w(at.size.width)
                .h(at.size.height)
                .child(frame)
        });
        let frames: Vec<_> = frames.collect();
        let all = div()
            .id("gadgets")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().relative().w_full().h(height).children(frames));
        let all = div().size_full().child(all);
        all.vertical_scrollbar(&self.scroll).into_any_element()
    }
}

/// The queries of a gadget that only Jira can answer, and that nobody asked in a while.
fn to_ask(content: &Content, here: &Here) -> Vec<ToAsk> {
    let own = match &content.filled {
        Filled::Problem(Problem::NeedsJira { jql }) => Some(jql),
        _ => content.jql.as_ref(),
    };
    let filters = match &content.filled {
        Filled::Filters(all) => &all[..],
        _ => &[],
    };
    let filters = filters.iter().filter(|it| it.count.is_some());
    let all = own.into_iter().chain(filters.map(|it| &it.jql));
    let ask = |text: &String| {
        let query = parse(text).ok().filter(|it| !is_history(it))?;
        let part = query.bind(here.names, here.index, here.now).err()?.part;
        let jql = for_jira(&query);
        let is_fresh = |at: DateTime<Utc>| here.now - at < FRESH;
        let last = here.store.answer(&jql).ok().flatten();
        let is_known = last.as_ref().is_some_and(|it| match it.by {
            AnsweredBy::Jira { at, .. } => is_fresh(at),
            AnsweredBy::Jirst => true,
        });
        let has_all = last.is_some_and(|it| it.complete);
        (!is_known).then_some(ToAsk {
            jql,
            query,
            part,
            has_all,
        })
    };
    all.filter_map(ask).collect()
}

impl Render for DashboardPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_behind(cx) {
            cx.defer_in(window, |this, window, cx| this.follow(window, cx));
        }
        let content = match self.nothing(cx) {
            Some(nothing) => nothing,
            None => self.drawn(window, cx),
        };
        let bar = self.about.clone().map(|about| self.bar(&about, cx));
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("dashboard")
            .aria_label(self.name().unwrap_or("Dashboard".into()))
            .test_support()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .children(bar)
            .child(div().flex_1().min_h_0().child(content))
    }
}
