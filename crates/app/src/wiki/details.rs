//! "Details" of a page, beside its text or over it: who made it, how long it is, how often people
//! looked at it, and what it has to do with other pages.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Pixels, Role,
    ScrollHandle, SharedString, Subscription, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, FilesOf, Kind, LeadsTo, Life, WikiAsk, WikiEvent,
        calls::{
            classification::{self, Level},
            versions::{self, Versions},
            views::{self, Views},
        },
        edits::FileRow,
        links::is_honest,
    },
};

use super::{
    actions::run_on_page,
    header,
    jira_work::Found,
    links::{Link, look_of},
    page::{PageView, has_text},
    page_files::is_stopped,
    profile::{Tab, named},
    rows::{EDGE, Rows, row},
    usual_keys,
};
use crate::{
    charts::{BarChart, ChartColour, ChartState, Series},
    palette::Command,
    panel::{date_text, day_text, time_text, when},
    shell::{Shell, thousands},
    shortcuts,
    theme::{ActiveRoles, inner_ring, lifted_shadow},
    ui::{self, person},
};

/// Of the column beside the text.
pub const WIDTH: Pixels = px(300.);
/// With this much, the text keeps its whole width next to the column. With less it goes over it.
pub const ROOM: Pixels = px(1090.);
/// How long the numbers of Confluence are kept.
const KEPT: TimeDelta = TimeDelta::hours(1);
/// A live doc has a new version every half a minute, and its versions aren't asked for that often.
const VERSIONS_KEPT: TimeDelta = TimeDelta::minutes(1);
/// What sync tells comes in bursts.
const REST: Duration = Duration::from_secs(1);
/// How many rows a list has before someone asks for more.
const FEW: usize = 5;
/// More isn't listed here.
pub const MOST: usize = 200;
/// How many weeks the chart of the views has.
const WEEKS: usize = 8;

pub struct Section {
    pub title: &'static str,
    /// Nothing when there is nothing to say.
    pub draw: fn(&PageView, &Details, &mut Context<PageView>) -> Option<AnyElement>,
}

/// From top to bottom, one line per feature. What only Confluence knows comes last, so that the
/// others stay where they are when it answers.
pub const SECTIONS: &[Section] = &[
    Section {
        title: "People",
        draw: people,
    },
    Section {
        title: "Status",
        draw: status,
    },
    Section {
        title: "Labels",
        draw: labels,
    },
    Section {
        title: "Length",
        draw: length,
    },
    Section {
        title: "Views",
        draw: seen,
    },
    Section {
        title: "Links to this page",
        draw: links_here,
    },
    Section {
        title: "Links on this page",
        draw: links_out,
    },
    Section {
        title: "Jira work",
        draw: jira_work,
    },
    Section {
        title: "Files",
        draw: files,
    },
    Section {
        title: "Classification",
        draw: level,
    },
    Section {
        title: "Contributors",
        draw: contributors,
    },
    Section {
        title: "Versions",
        draw: published,
    },
];

/// What only Confluence knows.
#[derive(Clone)]
pub struct FromSite {
    pub views: Result<Views, Asked>,
    pub versions: Result<Versions, Asked>,
    /// `Gone` without a level, also when the site has none.
    pub level: Result<Level, Asked>,
}

impl FromSite {
    fn ask(ask: &WikiAsk, kind: Kind, id: u64) -> FromSite {
        FromSite {
            views: ask.ask(|it| views::of(it, id)),
            versions: ask.ask(|it| versions::of(it, kind, id)),
            level: ask.ask(|it| classification::of(it, kind, id)),
        }
    }

    /// Why a part of it is missing, when it can come later. A refusal stays one.
    fn trouble(&self) -> Option<&Asked> {
        let errors = [
            self.views.as_ref().err(),
            self.versions.as_ref().err(),
            self.level.as_ref().err(),
        ];
        let mut errors = errors.into_iter().flatten();
        errors.find(|it| !is_refusal(it))
    }

    /// What it said before is better than nothing, for each part that has trouble now.
    fn over(self, old: &FromSite) -> FromSite {
        fn part<T: Clone>(new: Result<T, Asked>, old: &Result<T, Asked>) -> Result<T, Asked> {
            match new {
                Err(why) if !is_refusal(&why) && old.is_ok() => old.clone(),
                new => new,
            }
        }
        FromSite {
            views: part(self.views, &old.views),
            versions: part(self.versions, &old.versions),
            level: part(self.level, &old.level),
        }
    }
}

/// The views of a page between these moments.
type AskWeeks = dyn Fn(u64, &[DateTime<Utc>]) -> Result<Vec<u64>, Asked> + Send + Sync;

/// Both run on another thread. Tests of the screen answer it themselves.
#[derive(Clone)]
pub struct Asks {
    pub about: Arc<dyn Fn(Kind, u64) -> FromSite + Send + Sync>,
    pub weeks: Arc<AskWeeks>,
}

struct Kept {
    at: DateTime<Utc>,
    /// The moment of the version that the page had.
    version: Option<DateTime<Utc>>,
    said: Rc<FromSite>,
    /// Why a part of that is old or missing.
    trouble: Option<Asked>,
    /// How many times in a row there was trouble.
    tries: u32,
}

impl Kept {
    /// How long it still does, for a page with this version. Nothing when it is too old.
    fn is_good_for(&self, version: Option<DateTime<Utc>>, now: DateTime<Utc>) -> TimeDelta {
        let is_same = self.version == version;
        let wait = match (&self.trouble, is_same) {
            (Some(why), _) => {
                // Twice as long each time.
                let wait = VERSIONS_KEPT * (1 << self.tries.saturating_sub(1).min(6));
                let asked = match why {
                    Asked::SlowDown { wait } => TimeDelta::from_std(*wait).unwrap_or(KEPT),
                    _ => TimeDelta::zero(),
                };
                wait.min(KEPT).max(asked)
            }
            (None, true) => KEPT,
            (None, false) => VERSIONS_KEPT,
        };
        self.at + wait - now
    }
}

/// What all pages share.
#[derive(Clone, Default)]
pub struct Common {
    /// `None` without a way to Confluence.
    pub asks: Rc<RefCell<Option<Asks>>>,
    kept: Rc<RefCell<HashMap<u64, Kept>>>,
    levels: Rc<RefCell<Vec<Level>>>,
}

impl Common {
    pub fn asks(&self, ask: &WikiAsk) {
        self.asks.borrow_mut().get_or_insert_with(|| {
            let (about, weeks) = (ask.clone(), ask.clone());
            Asks {
                about: Arc::new(move |kind, id| FromSite::ask(&about, kind, id)),
                weeks: Arc::new(move |id, from| weeks.ask(|it| views::between(it, id, from))),
            }
        });
    }

    /// All levels of the site, to show one that isn't on the page yet.
    pub fn know_levels(&self, all: &[Level]) {
        *self.levels.borrow_mut() = all.to_vec();
    }

    /// What Confluence said can be different by now.
    pub fn forget(&self, id: u64) {
        self.kept.borrow_mut().remove(&id);
    }

    pub fn views(&self, id: u64) -> Option<u64> {
        let kept = self.kept.borrow();
        let kept = kept.get(&id)?;
        Some(kept.said.views.as_ref().ok()?.views)
    }

    pub fn hear(&self, event: &WikiEvent) {
        if let WikiEvent::Gone(ids) = event {
            self.kept.borrow_mut().retain(|id, _| !ids.contains(id));
        }
    }
}

/// What the local copy knows.
struct Known {
    links_here: Vec<Content>,
    /// Some pages aren't read, so there can be more.
    is_whole: bool,
    links_out: Vec<LeadsTo>,
    files: Vec<FileRow>,
}

/// The lists that can be made longer.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    Here,
    Out,
    Files,
    Work,
    Versions,
    Contributors,
}

impl Which {
    fn name(self) -> &'static str {
        match self {
            Which::Here => "links to this page",
            Which::Out => "links on this page",
            Which::Files => "files",
            Which::Work => "work items",
            Which::Versions => "versions",
            Which::Contributors => "contributors",
        }
    }
}

#[derive(Default)]
struct List {
    rows: Rows,
    is_long: bool,
}

impl List {
    fn shown(&self, count: usize) -> usize {
        count.min(if self.is_long { MOST } else { FEW })
    }
}

struct Chart {
    state: Entity<ChartState>,
    /// The Mondays that the weeks start on.
    from: Vec<NaiveDate>,
    /// `None` while Confluence is asked.
    views: Option<Result<Vec<u64>, Asked>>,
    _asking: Task<()>,
}

pub struct Details {
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    /// `None` until it is read. An error stays apart from having nothing.
    known: Option<Result<Known, StoreError>>,
    /// The work items of the page. `None` until those of Jira are read.
    work: Option<Result<Found, &'static str>>,
    /// What [`BoardArea::version`] was then.
    work_at: Option<u64>,
    _following: Option<Subscription>,
    _reading_work: Option<Task<()>>,
    said: Option<Rc<FromSite>>,
    /// Why a part of that is old or missing.
    trouble: Option<Asked>,
    chart: Option<Chart>,
    lists: [List; 6],
    /// These left while the keyboard can be on them.
    pub lost: Vec<FocusHandle>,
    _reading: Option<Task<()>>,
    /// Waits a moment before it reads again.
    resting: Option<Task<()>>,
    asking: Option<Task<()>>,
    /// Asks again once what is kept is old enough: about a new version, or after trouble.
    asks_later: Option<Task<()>>,
}

impl Details {
    fn new(cx: &mut Context<PageView>) -> Details {
        Details {
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            known: None,
            work: None,
            work_at: None,
            _following: None,
            _reading_work: None,
            said: None,
            trouble: None,
            chart: None,
            lists: Default::default(),
            lost: Vec::new(),
            _reading: None,
            resting: None,
            asking: None,
            asks_later: None,
        }
    }

    fn list(&self, which: Which) -> &List {
        &self.lists[which as usize]
    }

    fn known(&self) -> Option<&Known> {
        self.known.as_ref()?.as_ref().ok()
    }

    /// Gives every row a place for the keyboard.
    fn fit(&mut self, cx: &mut App) {
        let work = self.work.iter().flatten().flat_map(|it| &it.rows);
        let work: Vec<SharedString> = work.map(|it| it.key.clone().into()).collect();
        let keys: [Vec<SharedString>; 4] = match self.known() {
            Some(known) => {
                let id = |it: &Content| it.id.to_string().into();
                let to = |it: &LeadsTo| match it {
                    LeadsTo::Content(it) => id(it),
                    LeadsTo::Address { url, .. } => url.clone().into(),
                };
                let files = known.files.iter().map(|it| it.file.id.clone().into());
                [
                    known.links_here.iter().map(id).collect(),
                    known.links_out.iter().map(to).collect(),
                    files.collect(),
                    work,
                ]
            }
            None => [Vec::new(), Vec::new(), Vec::new(), work],
        };
        for (list, keys) in self.lists.iter_mut().zip(keys) {
            let count = list.shown(keys.len());
            self.lost
                .extend(list.rows.fit(keys.into_iter().take(count), cx));
        }
    }
}

/// The Mondays of the last weeks, with the one that isn't over.
fn mondays(today: NaiveDate) -> Vec<NaiveDate> {
    let monday = today - Days::new(today.weekday().num_days_from_monday().into());
    let weeks = (0..WEEKS as u64).rev();
    weeks.map(|it| monday - Days::new(7 * it)).collect()
}

/// In some places midnight doesn't exist when the clock goes forward.
fn start_of(day: NaiveDate) -> DateTime<Utc> {
    let start = day.and_time(NaiveTime::MIN);
    let hours = (0..4).map(|it| start + TimeDelta::hours(it));
    let mut local = hours.filter_map(|it| Local.from_local_datetime(&it).earliest());
    local.next().map_or(start.and_utc(), |it| it.to_utc())
}

impl PageView {
    /// Only pages and blog posts have them.
    pub fn can_have_details(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        let is_page = self.editor.is_none() && self.history.is_none();
        content.is_some_and(|it| has_text(it.kind)) && is_page
    }

    pub fn shows_details(&self) -> bool {
        self.details.is_some() && self.can_have_details()
    }

    /// The panel went away with the keyboard in it.
    pub(super) fn has_lost_details(&self, window: &Window, cx: &App) -> bool {
        let details = self.details.as_ref().filter(|_| !self.shows_details());
        details.is_some_and(|it| it.focus.contains_focused(window, cx))
    }

    pub fn toggle_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.details.take() {
            Some(_) => self.details_button.focus(window, cx),
            None => {
                let details = Details::new(cx);
                details.focus.focus(window, cx);
                self.details = Some(details);
                self.follow_work(cx);
                // They share one place.
                self.talks.panel = None;
                self.talks.open = None;
                self.talks_changed(cx);
                self.read_details(cx);
                self.ask_details(cx);
            }
        }
        cx.notify();
    }

    /// The page comes on the screen again, and heard nothing meanwhile.
    pub(super) fn refresh_details(&mut self, cx: &mut Context<Self>) {
        self.read_details(cx);
        self.ask_details(cx);
    }

    fn read_details(&mut self, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        details.resting = None;
        self.read_work(cx);
        let Some(details) = &mut self.details else {
            return;
        };
        let (id, site) = (self.id, self.site.clone());
        let read = move |store: &jirst_core::wiki::Store| {
            let mut files = store.file_rows(FilesOf::Page(id))?;
            // What waits first, or a long list hides it.
            files.sort_by_cached_key(|it| (it.edits.is_empty(), it.file.name.to_lowercase()));
            Ok(Known {
                links_here: store.links_to(&site, id)?,
                is_whole: store.knows_all_links()?,
                links_out: store.leads_to(&site, id)?,
                files,
            })
        };
        let reading = self.copy.read_soon(read, cx);
        details._reading = Some(cx.spawn(async move |this, cx| {
            let known = reading.await.transpose();
            let _ = this.update(cx, |this, cx| {
                let Some(details) = &mut this.details else {
                    return;
                };
                // What shows stays when it can't be read now.
                if let Some(known) = known
                    && (known.is_ok() || details.known().is_none())
                {
                    details.known = Some(known);
                    details.fit(cx);
                }
                cx.notify();
            });
        }));
    }

    /// Reads the work items again after those of Jira changed.
    fn follow_work(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let area = shell.read(cx).board_area.clone();
        let following = cx.observe(&area, |page, area, cx| {
            let now = Some(area.read(cx).version());
            let details = page.details.as_mut().filter(|it| it.work_at != now);
            if let Some(details) = details {
                details.work_at = now;
                page.read_work(cx);
            }
        });
        if let Some(details) = &mut self.details {
            details.work_at = Some(area.read(cx).version());
            details._following = Some(following);
        }
    }

    fn read_work(&mut self, cx: &mut Context<Self>) {
        let macros = self.macros.clone();
        let Some(details) = &mut self.details else {
            return;
        };
        let is_first = details.work.is_none();
        details._reading_work = Some(cx.spawn(async move |this, cx| {
            // What sync tells comes in bursts, and the last one counts.
            if !is_first {
                cx.background_executor().timer(REST).await;
            }
            let Some(reading) = cx.update(|cx| macros.work_items(cx)) else {
                return;
            };
            let work = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(details) = &mut this.details else {
                    return;
                };
                // What shows stays when it can't be read now.
                if work.is_ok() || !matches!(details.work, Some(Ok(_))) {
                    details.work = Some(work);
                    details.fit(cx);
                }
                cx.notify();
            });
        }));
    }

    /// Asks Confluence, unless what it said is recent enough.
    fn ask_details(&mut self, cx: &mut Context<Self>) {
        self.ask_details_at(Utc::now(), cx);
    }

    fn ask_details_at(&mut self, now: DateTime<Utc>, cx: &mut Context<Self>) {
        let common = self.common_details.clone();
        let (Some(details), Some(about)) = (&mut self.details, &self.about) else {
            return;
        };
        let (id, kind) = (self.id, about.content.kind);
        // What it says about a classification that is on its way is old soon.
        let has_new_level = about.new_level.is_some();
        let version = about.content.version.map(|it| it.at);
        // Confluence doesn't know it yet, or nobody could look at it.
        if is_new(id) || about.content.status == Life::Draft || details.asking.is_some() {
            return;
        }
        if let Some(kept) = common.kept.borrow().get(&id) {
            (details.said, details.trouble) = (Some(kept.said.clone()), kept.trouble.clone());
            details.asks_later = None;
            let rest = kept.is_good_for(version, now);
            if rest > TimeDelta::zero() {
                if kept.version != version || kept.trouble.is_some() {
                    details.asks_later = Some(cx.spawn(async move |this, cx| {
                        let wait = rest.to_std().unwrap_or_default();
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |this, cx| this.ask_details_at(now + rest, cx));
                    }));
                }
                return;
            }
        }
        let asks = common.asks.borrow().clone();
        let Some(asks) = asks else {
            details.trouble = Some(Asked::Offline);
            details.said.get_or_insert_with(|| {
                Rc::new(FromSite {
                    views: Err(Asked::Offline),
                    versions: Err(Asked::Offline),
                    level: Err(Asked::Offline),
                })
            });
            return;
        };
        details.asking = Some(cx.spawn(async move |this, cx| {
            let asking = cx.background_spawn(async move { (asks.about)(kind, id) });
            let mut said: FromSite = asking.await;
            let _ = this.update(cx, |this: &mut PageView, cx| {
                if let Ok(it) = &mut said.versions {
                    it.names.extend(this.copy.names_of(&it.accounts));
                }
                let is_here = this.about.is_some();
                let Some(details) = &mut this.details else {
                    return;
                };
                details.asking = None;
                if !is_here {
                    return;
                }
                let trouble = said.trouble().cloned();
                let has_new_views = said.views.is_ok();
                let tries = common.kept.borrow().get(&id).map_or(0, |it| it.tries);
                let kept = Kept {
                    at: Utc::now(),
                    version: version.filter(|_| !has_new_level),
                    said: Rc::new(match &details.said {
                        Some(old) => said.over(old),
                        None => said,
                    }),
                    tries: trouble.as_ref().map_or(0, |_| tries + 1),
                    trouble,
                };
                common.kept.borrow_mut().insert(id, kept);
                if has_new_views && details.chart.is_some() {
                    this.ask_weeks(cx);
                }
                // Shows it, and plans the next question when there was trouble or when the page has
                // a new version since this one.
                this.ask_details(cx);
                cx.notify();
            });
        }));
    }

    fn ask_details_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(details) = &mut self.details {
            details.trouble = None;
            // The button is gone now.
            details.focus.focus(window, cx);
        }
        self.ask_details_now(cx);
        cx.notify();
    }

    /// Without waiting until what is kept is old enough.
    pub(super) fn ask_details_now(&mut self, cx: &mut Context<Self>) {
        self.common_details.kept.borrow_mut().remove(&self.id);
        if let Some(details) = &mut self.details {
            // An answer that is on its way can be from before.
            details.asking = None;
        }
        self.ask_details(cx);
    }

    /// As if Confluence is slow.
    #[cfg(test)]
    pub(super) fn hold_question(&mut self, cx: &mut Context<Self>) {
        let slow = cx.spawn(async |_, _| std::future::pending().await);
        self.details.as_mut().unwrap().asking = Some(slow);
    }

    /// Something changed, here or elsewhere.
    pub(super) fn details_hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        match event {
            WikiEvent::Gone(ids) => {
                if ids.contains(&self.id) {
                    (details.known, details.said) = (None, None);
                    (details.work, details._reading_work) = (None, None);
                    (details.chart, details.asking) = (None, None);
                    (details.trouble, details.asks_later) = (None, None);
                } else if let Some(Ok(known)) = &mut details.known {
                    // Nothing of it stays, also not in what is being read.
                    let is_gone = |it: &Content| ids.contains(&it.id);
                    known.links_here.retain(|it| !is_gone(it));
                    known
                        .links_out
                        .retain(|it| !matches!(it, LeadsTo::Content(it) if is_gone(it)));
                }
                details.fit(cx);
                self.read_details(cx);
            }
            // Its files show what waits.
            WikiEvent::Edits => self.read_details(cx),
            WikiEvent::Changed(ids) if ids.contains(&self.id) => {
                self.read_details(cx);
                self.ask_details(cx);
            }
            WikiEvent::Changed(_) | WikiEvent::Tree(_) if details.resting.is_none() => {
                details.resting = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(REST).await;
                    let _ = this.update(cx, |this, cx| this.read_details(cx));
                }));
            }
            // The connection is back.
            WikiEvent::Problem(None) => {
                if details.trouble.is_some() {
                    self.ask_details_now(cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Views per week, or not any more.
    fn toggle_chart(&mut self, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        if details.chart.take().is_none() {
            self.ask_weeks(cx);
        }
        cx.notify();
    }

    /// The weeks that show stay until the new ones are here.
    fn ask_weeks(&mut self, cx: &mut Context<Self>) {
        let (id, asks) = (self.id, self.common_details.asks.borrow().clone());
        let Some(details) = &mut self.details else {
            return;
        };
        let from = mondays(Local::now().date_naive());
        let starts: Vec<_> = from.iter().copied().map(start_of).collect();
        let asking = cx.background_spawn(async move {
            let asks = asks.ok_or(Asked::Offline)?;
            (asks.weeks)(id, &starts)
        });
        let old = details.chart.take().filter(|it| it.from == from);
        details.chart = Some(Chart {
            state: cx.new(|cx| ChartState::new(cx)),
            from,
            views: old.and_then(|it| it.views),
            _asking: cx.spawn(async move |this, cx| {
                let views = asking.await;
                let _ = this.update(cx, |this: &mut PageView, cx| {
                    let details = this.details.as_mut();
                    if let Some(chart) = details.and_then(|it| it.chart.as_mut()) {
                        chart.views = Some(views);
                    }
                    cx.notify();
                });
            }),
        });
    }

    fn show_all(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        let list = &mut details.lists[which as usize];
        list.is_long = true;
        details.fit(cx);
        // The button is gone. Reading goes on at the first row that came.
        let next = details.list(which).rows.focus(FEW).cloned();
        next.unwrap_or_else(|| details.focus.clone())
            .focus(window, cx);
        cx.notify();
    }

    fn press_in_details(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(details) = &mut self.details else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        if event.keystroke.key == "escape" {
            self.toggle_details(window, cx);
            return cx.stop_propagation();
        }
        if details
            .lists
            .iter_mut()
            .any(|it| it.rows.press(event, window, cx))
        {
            return cx.notify();
        }
        if !details.focus.is_focused(window) {
            return;
        }
        if scroll_with(&details.scroll, event) {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// Scrolls with the keys for that, and says whether this was one.
pub(super) fn scroll_with(scroll: &ScrollHandle, event: &KeyDownEvent) -> bool {
    if event.keystroke.modifiers.modified() {
        return false;
    }
    let page = scroll.bounds().size.height * 0.9;
    let mut offset = scroll.offset();
    let end = -scroll.max_offset().y;
    offset.y = match event.keystroke.key.as_str() {
        "down" => offset.y - px(40.),
        "up" => offset.y + px(40.),
        "pagedown" => offset.y - page,
        "pageup" => offset.y + page,
        "home" => px(0.),
        "end" => end,
        _ => return false,
    };
    offset.y = offset.y.max(end).min(px(0.));
    scroll.set_offset(offset);
    true
}

/// In the row above the page.
pub fn button(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if !page.can_have_details() {
        return None;
    }
    let is_on = page.details.is_some();
    let button = ui::chosen(Button::new("page-details").small(), is_on, cx)
        .icon(IconName::Info)
        .tooltip("Details")
        .accessibility_label("Details")
        .toggled(is_on)
        .track_focus(&page.details_button)
        .on_click(cx.listener(|page, _, window, cx| page.toggle_details(window, cx)));
    Some(button.into_any_element())
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    if !pages.iter().any(|it| it.read(cx).can_have_details()) {
        return Vec::new();
    }
    let is_on = pages.iter().any(|it| it.read(cx).shows_details());
    vec![Command {
        name: match is_on {
            true => "Show or hide details of this page",
            false => "Show details of this page",
        }
        .into(),
        icon: IconName::Info,
        keys: Some(usual_keys::DETAILS),
        run: turn,
    }]
}

/// Shows the details of the page that someone reads, or hides them.
pub fn turn(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let page = shell.read_page(window, cx);
    if let Some(page) = page.filter(|it| it.read(cx).can_have_details()) {
        // It reads the shell, which is busy until this is done.
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| page.toggle_details(window, cx));
        });
    }
}

/// The whole panel. `is_over` when it lies on the text.
pub fn panel(
    page: &PageView,
    is_over: bool,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let details = page.details.as_ref().filter(|_| page.can_have_details())?;
    let roles = cx.roles();
    let has_keyboard = details.focus.is_focused(window) && window.last_input_was_keyboard();
    let sections = SECTIONS.iter().filter_map(|it| {
        let drawn = (it.draw)(page, details, cx)?;
        let section = v_flex()
            .id(it.title)
            .role(Role::Group)
            .aria_label(it.title)
            .test_support()
            .flex_shrink_0()
            .gap_1p5()
            .child(ui::section(it.title, cx))
            .child(drawn);
        Some(section)
    });
    let sections: Vec<_> = sections.collect();
    // Without the views it is already in their place.
    let views = details.said.as_ref().map(|it| &it.views);
    let has_views = views.is_some_and(|it| it.as_ref().err().is_none_or(is_refusal));
    let trouble = has_views.then(|| trouble(details, cx)).flatten();
    // Only for a screen reader: what is on the screen says it too.
    let heard = heard(details).unwrap_or_default();
    let heard = div()
        .absolute()
        .size_0()
        .overflow_hidden()
        .child(LiveRegion::new("details-heard", heard));
    let close = Button::new("close-details")
        .ghost()
        .xsmall()
        .icon(IconName::X)
        .tooltip("Close")
        .accessibility_label("Close details")
        .on_click(cx.listener(|page, _, window, cx| page.toggle_details(window, cx)));
    let top = h_flex()
        .flex_shrink_0()
        .justify_between()
        .pl_4()
        .pr_2()
        .pt_3()
        .pb_1()
        .child(
            div()
                .id("details-title")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label("Details")
                .test_support()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child("Details"),
        )
        .child(close);
    let list = v_flex()
        .id("details-sections")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&details.scroll)
        .px_4()
        .pt_2()
        .pb_6()
        .gap_4()
        .text_sm()
        .children(sections)
        .children(trouble);
    // The first one is on top.
    let mut shadow = Vec::new();
    if has_keyboard {
        shadow.push(inner_ring(roles.accent_text, 2.));
    }
    if is_over {
        shadow.extend(lifted_shadow(cx));
    }
    let panel = v_flex()
        .id("details")
        .role(Role::Complementary)
        .aria_label("Details of this page")
        .test_support()
        .key_context(shortcuts::DETAILS)
        .track_focus(&details.focus)
        .on_key_down(cx.listener(PageView::press_in_details))
        .w(WIDTH)
        .max_w_full()
        .flex_shrink_0()
        .h_full()
        .border_l_1()
        .border_color(roles.line)
        .when(is_over, |it| {
            let it = it.absolute().top_0().right_0().occlude();
            it.bg(roles.raised)
        })
        .shadow(shadow)
        .child(heard)
        .child(top)
        .child(list)
        .vertical_scrollbar(&details.scroll);
    Some(panel.into_any_element())
}

fn muted(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .min_w_0()
        .text_color(cx.roles().text_muted)
        .child(text.into())
}

/// The same as a line that a screen reader can get to.
fn note(id: impl Into<gpui_kit::ElementId>, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = text.into();
    let line = muted(text.clone(), cx).id(id).role(Role::Label);
    line.aria_label(text).test_support().into_any_element()
}

/// Someone, and what they have to do with it: behind the name, or below it when that is long.
fn someone(
    id: impl Into<gpui_kit::ElementId>,
    name: Option<SharedString>,
    account: Option<&str>,
    what: String,
    is_below: bool,
    cx: &App,
) -> AnyElement {
    let shown = name.clone().unwrap_or_else(|| "Someone".into());
    h_flex()
        .id(id)
        .role(Role::ListItem)
        .aria_label(format!("{shown}, {what}"))
        .test_support()
        .min_w_0()
        .gap_2()
        .when(is_below, |it| it.items_start())
        .child(
            // In the middle of the name.
            div()
                .when(is_below, |it| it.pt_0p5())
                .child(person(name, cx).of(account.map(String::from)).tiny()),
        )
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .child(named(
                    "who",
                    account,
                    &shown,
                    Tab::Stop,
                    div().truncate().child(shown.clone()),
                    cx,
                ))
                .when(is_below, |it| it.child(muted(what.clone(), cx).text_xs())),
        )
        .when(!is_below, |it| it.child(muted(what, cx).flex_shrink_0()))
        .into_any_element()
}

fn people(page: &PageView, _: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let about = page.about.as_ref()?;
    let (content, now) = (&about.content, Utc::now());
    let owner = content.owner.as_deref().map(|id| {
        let owner = "Owner".to_string();
        someone(
            "details-owner",
            about.owner.clone(),
            Some(id),
            owner,
            true,
            cx,
        )
    });
    let can_change = super::owner::no_new_owner(&about.target).is_none();
    let owner = owner.map(|owner| {
        let row = h_flex().items_start().gap_2();
        let button = can_change.then(|| {
            let button = change("change-owner", "Change").accessibility_label("Change owner");
            button.on_click(run_on_page(super::owner::open, cx))
        });
        let row = row.child(div().flex_1().min_w_0().child(owner));
        row.children(button).into_any_element()
    });
    let made = content.made.map(|at| {
        let what = format!("Made it on {}", date_text(at));
        let by = content.made_by.as_deref();
        someone("details-made", about.made_by.clone(), by, what, true, cx)
    });
    let changed = content.version.map(|version| {
        let what = format!("Changed it {}", when(version.at, now));
        let by = content.changed_by.as_deref();
        someone(
            "details-changed",
            about.changed_by.clone(),
            by,
            what,
            true,
            cx,
        )
    });
    let all: Vec<_> = [owner, made, changed].into_iter().flatten().collect();
    (!all.is_empty()).then(|| v_flex().gap_1p5().children(all).into_any_element())
}

fn change(id: &'static str, label: &'static str) -> Button {
    // Without the pencil it looks like one of the values.
    let button = Button::new(id).ghost().xsmall().label(label);
    button.icon(IconName::Pencil)
}

fn status(page: &PageView, _: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let extras = page.about.as_ref()?.content.extras.as_ref()?;
    let can_change = page.about.as_ref()?.target.no_change().is_none();
    let inside = match &extras.status {
        Some(status) => header::status_button(page, status, cx),
        // Its words stand below those of the heading.
        None if can_change => div()
            .ml_neg_1()
            .child(
                change("set-status", "Set status").on_click(run_on_page(super::status::open, cx)),
            )
            .into_any_element(),
        None => return None,
    };
    Some(h_flex().child(inside).into_any_element())
}

fn labels(page: &PageView, _: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let target = &page.about.as_ref()?.target;
    let can_change = target.content.extras.is_some() && target.no_change().is_none();
    let chips = header::label_chips(page, cx);
    let add = can_change.then(|| {
        let add = change("change-labels", "Change labels");
        add.on_click(run_on_page(super::page_labels::open, cx))
    });
    if chips.is_none() && add.is_none() {
        return None;
    }
    let row = h_flex().gap_1p5().flex_wrap();
    let row = row.children(chips.into_iter().flatten()).children(add);
    Some(row.into_any_element())
}

pub fn read_time(minutes: usize) -> String {
    format!("{} min read", thousands(minutes as u64))
}

fn counted(count: u64, one: &str, more: &str) -> String {
    let name = if count == 1 { one } else { more };
    format!("{} {name}", thousands(count))
}

fn length(page: &PageView, _: &Details, _: &mut Context<PageView>) -> Option<AnyElement> {
    let minutes = page.minutes()?;
    let words = counted(page.words as u64, "word", "words");
    let text = format!("{}, {words}", read_time(minutes));
    Some(said("details-length", text).into_any_element())
}

/// A line that a screen reader can get to.
fn said(id: &'static str, text: String) -> impl IntoElement {
    let line = div().id(id).role(Role::Label).aria_label(text.clone());
    line.test_support().child(text)
}

/// Views need a line from the start, so what is below it stays where it is.
fn seen(_: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let views = details.said.as_ref().map(|it| &it.views);
    let Some(views) = views.filter(|it| it.as_ref().err().is_none_or(is_refusal)) else {
        return trouble(details, cx).or_else(|| {
            let is_asking = details.asking.is_some();
            is_asking.then(|| note("details-asking", "Asking Confluence…", cx))
        });
    };
    let Ok(views) = views else {
        return Some(note("details-views", NO_VIEWS, cx));
    };
    let text = views_text(views);
    if views.views == 0 {
        return Some(said("details-views", text).into_any_element());
    }
    let is_on = details.chart.is_some();
    let label = if is_on { "Hide weeks" } else { "Per week" };
    let toggle = Button::new("views-per-week")
        .ghost()
        .xsmall()
        .label(label)
        .accessibility_label("Views per week")
        .toggled(is_on)
        .on_click(cx.listener(|page, _, _, cx| page.toggle_chart(cx)));
    let row = h_flex()
        .justify_between()
        .gap_2()
        .child(said("details-views", text))
        .child(toggle);
    let chart = details.chart.as_ref().map(|it| weeks(it, cx));
    Some(
        v_flex()
            .gap_2()
            .child(row)
            .children(chart)
            .into_any_element(),
    )
}

fn views_text(views: &Views) -> String {
    if views.views == 0 {
        return "Nobody looked at it in the browser yet.".into();
    }
    format!(
        "{} by {}",
        counted(views.views, "view", "views"),
        counted(views.viewers, "viewer", "viewers")
    )
}

const NO_VIEWS: &str = "Confluence doesn't show you the views of this page.";

const CHART_HEIGHT: Pixels = px(130.);

fn weeks(chart: &Chart, cx: &App) -> AnyElement {
    let instead = |note| div().h(CHART_HEIGHT).child(note).into_any_element();
    let views = match &chart.views {
        None => return instead(note("weeks-asking", "Asking Confluence…", cx)),
        Some(Err(why)) => return instead(note("weeks-trouble", format!("{why}."), cx)),
        Some(Ok(views)) => views,
    };
    let names = chart.from.iter().map(|it| it.format("%-d %b").to_string());
    let points = views.iter().enumerate();
    let points = points.map(|(at, views)| (at as f64, *views as f64));
    let label = format!(
        "Views per week since {}",
        chart
            .from
            .first()
            .map(|it| day_text(*it))
            .unwrap_or_default()
    );
    BarChart::new(&chart.state, label, "No views in these weeks", names)
        .height(CHART_HEIGHT)
        .bars(Series::new("Views", ChartColour::One, points))
        .into_any_element()
}

/// The end of a list that has more.
fn more(
    which: Which,
    count: usize,
    details: &Details,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    if details.list(which).is_long {
        let text = format!("These are the first {MOST} of {}.", thousands(count as u64));
        let id = ("details-limit", which as usize);
        return (count > MOST).then(|| note(id, text, cx));
    }
    (count > FEW).then(|| {
        let button = Button::new(("details-more", which as usize))
            .ghost()
            .xsmall()
            .label(format!("Show all {}", thousands(count as u64)))
            .accessibility_label(format!(
                "Show all {} {}",
                thousands(count as u64),
                which.name()
            ))
            .on_click(cx.listener(move |page, _, window, cx| page.show_all(which, window, cx)));
        // Its words stand below those of the heading.
        h_flex().ml_neg_1().child(button).into_any_element()
    })
}

fn list_of(
    id: &'static str,
    rows: impl IntoIterator<Item = AnyElement>,
    more: Option<AnyElement>,
    has_buttons: bool,
) -> gpui_kit::Div {
    let list = v_flex().id(id).role(Role::List).test_support();
    let list = list.when(has_buttons, |it| it.mx(-EDGE));
    v_flex()
        .gap_0p5()
        .child(list.gap_0p5().children(rows))
        .children(more)
}

fn unread(details: &Details, cx: &App) -> Option<AnyElement> {
    let has_failed = matches!(details.known, Some(Err(_)));
    let text = "Jirst can't read its copy of Confluence.";
    has_failed.then(|| note("details-unread", text, cx))
}

fn links_here(
    page: &PageView,
    details: &Details,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let Some(known) = details.known() else {
        return unread(details, cx);
    };
    let (all, list) = (&known.links_here, details.list(Which::Here));
    let rows = all.iter().take(list.shown(all.len())).enumerate();
    let rows: Vec<_> = rows
        .map(|(at, it)| {
            let (icon, kind) = look_of(it.kind, it.live);
            let button = row(
                Button::new(("link-here", at)),
                icon,
                it.title.clone().into(),
                &kind.to_lowercase(),
            );
            let button = list.rows.button(at, button);
            let row = header::to_content(button, it.id, page, cx).w_full();
            row.into_any_element()
        })
        .collect();
    let gaps = match (known.is_whole, all.is_empty()) {
        (true, false) => None,
        (true, true) => Some("No page links to it."),
        (false, true) => Some("None found yet. Jirst hasn't read the text of every page."),
        (false, false) => Some("There can be more. Jirst hasn't read the text of every page."),
    };
    let more = more(Which::Here, all.len(), details, cx);
    let list = list_of("links-here", rows, more, true);
    Some(
        list.children(gaps.map(|it| note("links-here-note", it, cx)))
            .into_any_element(),
    )
}

fn links_out(page: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let (all, list) = (&details.known()?.links_out, details.list(Which::Out));
    if all.is_empty() {
        return None;
    }
    let rows = all.iter().take(list.shown(all.len())).enumerate();
    let rows: Vec<_> = rows
        .map(|(at, it)| {
            let id = ("link-out", at);
            match it {
                LeadsTo::Content(it) => {
                    let (icon, kind) = look_of(it.kind, it.live);
                    let title = it.title.clone().into();
                    let button = row(Button::new(id), icon, title, &kind.to_lowercase());
                    let button = list.rows.button(at, button);
                    header::to_content(button, it.id, page, cx).w_full()
                }
                LeadsTo::Address { url, words } => {
                    let title = page.title_of(url);
                    let words = match (title, words.trim()) {
                        (Some(title), _) => title.text,
                        (None, "") => url.clone(),
                        (None, words) => words.into(),
                    };
                    let link = Link::new(url.clone().into(), !is_honest(&words, url));
                    let hint = match words.len() >= ui::LONG_NAME && words != *url {
                        true => format!("{words}\n{url}"),
                        false => url.clone(),
                    };
                    let button =
                        row(Button::new(id), IconName::Link, words.into(), "link").tooltip(hint);
                    let button = list.rows.button(at, button);
                    header::to_link(button, id.into(), link.from(page.place), cx).w_full()
                }
            }
            .into_any_element()
        })
        .collect();
    let more = more(Which::Out, all.len(), details, cx);
    Some(list_of("links-out", rows, more, true).into_any_element())
}

fn jira_work(page: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let found = match details.work.as_ref()? {
        Ok(found) => found,
        Err(why) => {
            return Some(note("work-unread", *why, cx));
        }
    };
    let list = details.list(Which::Work);
    let rows = found.rows.iter().take(list.shown(found.rows.len()));
    let rows = rows.enumerate().map(|(at, it)| {
        let button = list.rows.button(at, it.button(at, cx));
        let link = Link::new(it.url.clone().into(), false).from(page.place);
        let row = header::to_link(button, ("jira-work", at).into(), link, cx);
        row.w_full().into_any_element()
    });
    let rows: Vec<_> = rows.collect();
    let gaps = match found.count {
        0 => "None found. Jirst knows the web links of a work item once you opened it.",
        _ => "There can be more. Jirst knows the web links of a work item once you opened it.",
    };
    let more = more(Which::Work, found.count, details, cx);
    let list = list_of("jira-work", rows, more, true).child(note("jira-work-note", gaps, cx));
    Some(list.into_any_element())
}

fn files(page: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let (all, list) = (&details.known()?.files, details.list(Which::Files));
    let may_add = page.may_add_files();
    if all.is_empty() && !may_add {
        return None;
    }
    let now = Utc::now();
    let rows = all.iter().take(list.shown(all.len())).enumerate();
    let rows: Vec<_> = rows
        .map(|(at, it)| {
            // The list of files says more about one that waits.
            let ago = match it.edits.is_empty() {
                true => when(it.file.version.at, now),
                false if it.edits.iter().any(is_stopped) => "not saved".into(),
                false => "waiting".into(),
            };
            let button = row(
                Button::new(("details-file", at)),
                IconName::Paperclip,
                it.file.name.clone().into(),
                &match it.edits.is_empty() {
                    true => format!("changed {ago}"),
                    false => ago.clone(),
                },
            );
            let (file, opens) = (it.file.clone(), it.edits.is_empty());
            list.rows
                .button(at, button)
                .child(muted(ago, cx).flex_shrink_0())
                .on_click(cx.listener(move |page, _, window, cx| match opens {
                    true => page.open_soon(file.clone(), cx),
                    false => page.show_files(window, cx),
                }))
                .into_any_element()
        })
        .collect();
    let more = more(Which::Files, all.len(), details, cx);
    let button = |id: &'static str, label: &'static str| Button::new(id).small().label(label);
    let every = (!all.is_empty()).then(|| {
        button("details-all-files", "Show as a list")
            .on_click(cx.listener(|page, _, window, cx| page.show_files(window, cx)))
    });
    let add = may_add.then(|| {
        button("details-add-files", "Add files")
            .icon(IconName::Plus)
            .on_click(cx.listener(|page, _, window, cx| page.choose_files(window, cx)))
    });
    let buttons = h_flex().flex_wrap().gap_1p5().children(add).children(every);
    let list = list_of("details-files", rows, more, true).gap_1p5();
    Some(list.child(buttons).into_any_element())
}

fn level(page: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let known = page.common_details.levels.borrow();
    let said = || details.said.as_ref()?.level.as_ref().ok();
    let (name, level) = match &page.about.as_ref()?.new_level {
        None => {
            let level = said()?;
            (level.name.clone(), Some(level))
        }
        Some(None) => ("The level of the space".into(), None),
        Some(Some(id)) => {
            let mut all = known.iter().chain(said());
            let level = all.find(|it| it.id == *id);
            // After a restart nobody asked for their names yet.
            let name = level.map_or("Another level, on its way".into(), |it| it.name.clone());
            (name, level)
        }
    };
    let about = level.map(|it| [&it.description, &it.guideline]);
    let about = about.into_iter().flatten().filter(|it| !it.is_empty());
    let about = about.enumerate();
    let about = about.map(|(at, it)| note(("details-level-about", at), it.clone(), cx));
    let name = self::said("details-level", name);
    let target = &page.about.as_ref()?.target;
    let button = super::owner::no_new_level(target).is_none().then(|| {
        let button = change("change-level", "Change").accessibility_label("Change classification");
        button.on_click(run_on_page(super::owner::classify, cx))
    });
    let name = h_flex()
        .justify_between()
        .gap_2()
        .child(name)
        .children(button);
    let all = v_flex().gap_1().child(name).children(about);
    Some(all.into_any_element())
}

fn contributors(_: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let versions = details.said.as_ref()?.versions.as_ref().ok()?;
    let all = &versions.contributors;
    if all.is_empty() {
        return None;
    }
    let shown = details.list(Which::Contributors).shown(all.len());
    let rows = all.iter().take(shown).enumerate();
    let rows: Vec<_> = rows
        .map(|(at, (id, count))| {
            let name = versions.names.get(id).map(SharedString::from);
            let what = counted(*count as u64, "version", "versions");
            someone(
                ("contributor", at),
                name,
                Some(id.as_str()),
                what,
                false,
                cx,
            )
        })
        .collect();
    let gaps = (!versions.is_whole).then(|| {
        let count = thousands(versions.all.len() as u64);
        let text = format!("Counted in the last {count} versions.");
        note("contributors-note", text, cx)
    });
    let more = more(Which::Contributors, all.len(), details, cx);
    let list = list_of("contributors", rows, more, false);
    Some(list.children(gaps).into_any_element())
}

fn published(_: &PageView, details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let versions = details.said.as_ref()?.versions.as_ref().ok()?;
    let (all, now) = (&versions.all, Utc::now());
    let shown = details.list(Which::Versions).shown(all.len());
    let rows = all.iter().take(shown).enumerate();
    let rows: Vec<_> = rows
        .map(|(at, it)| {
            let name = it.by.as_ref().and_then(|by| versions.names.get(by));
            let name = name.map_or("Someone", String::as_str);
            let (number, ago) = (it.version.number, when(it.version.at, now));
            let exact = SharedString::from(time_text(it.version.at));
            let comment = it.comment.trim().to_string();
            let line = format!("Version {number} by {name}");
            v_flex()
                .id(("version", at))
                .role(Role::ListItem)
                .aria_label(match comment.is_empty() {
                    true => format!("{line}, {ago}"),
                    false => format!("{line}, {ago}. {comment}"),
                })
                .test_support()
                .py_0p5()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(div().min_w_0().flex_1().child(ui::name("version", line)))
                        .child(muted(ago, cx).id("when").flex_shrink_0().tooltip(
                            move |window, cx| Tooltip::new(exact.clone()).build(window, cx),
                        )),
                )
                .when(!comment.is_empty(), |it| it.child(muted(comment, cx)))
                .into_any_element()
        })
        .collect();
    let more = more(Which::Versions, all.len(), details, cx);
    let open = Button::new("open-history")
        .small()
        .icon(IconName::RotateCcwClock)
        .label("Version history")
        .on_click(cx.listener(|page, _, window, cx| page.toggle_history(window, cx)));
    let list = (!all.is_empty()).then(|| list_of("versions", rows, more, false))?;
    let list = v_flex().gap_2().items_start().child(list.w_full());
    Some(list.child(open).into_any_element())
}

/// Then asking again gives the same.
fn is_refusal(why: &Asked) -> bool {
    matches!(why, Asked::NotAllowed | Asked::Gone)
}

fn trouble_text(details: &Details) -> Option<String> {
    let why = details.trouble.as_ref()?;
    Some(format!("{why}. A part of the details is missing or old."))
}

/// What a screen reader says when Confluence answered.
fn heard(details: &Details) -> Option<String> {
    trouble_text(details).or_else(|| match &details.said.as_ref()?.views {
        Ok(views) => Some(views_text(views)),
        Err(why) => is_refusal(why).then(|| NO_VIEWS.into()),
    })
}

/// Why something of Confluence is missing.
fn trouble(details: &Details, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let text = trouble_text(details)?;
    let again = Button::new("ask-details-again")
        .small()
        .label("Try again")
        .accessibility_label("Try again to get the details")
        .on_click(cx.listener(|page, _, window, cx| page.ask_details_again(window, cx)));
    let line = v_flex()
        .gap_2()
        .items_start()
        .child(note("details-trouble", text, cx))
        .child(again);
    Some(line.into_any_element())
}

#[cfg(test)]
#[path = "details_tests.rs"]
mod tests;
