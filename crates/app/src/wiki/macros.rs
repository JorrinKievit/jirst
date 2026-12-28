//! The macros of a page on the screen. [`Works`] has them worked out on another thread, or by
//! Confluence when Jirst can't, and there is a view for each place in the text that has one.

mod chart;
mod contents;
mod database;
mod fallback;
mod files;
mod jira;
mod links;
mod lists;
mod maker;
mod people;
mod plain;
mod reuse;
mod search;
mod synced;
mod table;
mod tasks;
mod tree;

#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, IntoElement, Pixels, Render, Role,
    SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{ElementExt, Icon, h_flex, skeleton::Skeleton, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block, Inline, Macro},
    edits::is_new,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Asked, FilesOf, Store, WikiAsk, WikiEvent, cql,
        jira::{macros_in, work_of},
        links::link_to,
        macros::{
            self, Contents, Converter, Gallery, Kept, LabelList, LinkTo, Linked, NoResult, Out,
            Pages, People, Reused, SearchBox, Table, TaskNews, TaskTable, Web,
        },
    },
};
use serde_json::Value;
use url::Url;

pub(crate) use self::chart::{ChartPart, chart_in_editor};
pub(super) use self::plain::Plain;
use super::{
    copy::{Away, WikiCopy},
    jira_work::{self, Found},
    media::AskFiles,
    rows::Rows,
};
use crate::{
    board::BoardArea,
    panel::rich_text::{Around, Macros, RichText, Seat, Shown, Synced},
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
};

/// What sync tells comes in bursts. The macros are worked out again at most once in this time.
const REST: Duration = Duration::from_secs(1);
/// Until it asks for labels of files again, and twice as long each time after that.
const LABEL_REST: Duration = Duration::from_secs(30);
/// After so many it waits until someone opens the page again, or the connection is back.
const LABEL_TRIES: u32 = 6;
/// How many macros of a page wait for Confluence at once. It also has a limit for all pages.
const AT_ONCE: usize = 4;

/// Has Confluence work out a macro that is on this page, in this text.
type Convert =
    dyn Fn(&Macro, u64, &Value, &mut Away, DateTime<Utc>) -> Result<Kept, NoResult> + Send + Sync;

/// What the macros of all pages share.
#[derive(Clone, Default)]
pub struct Common {
    /// `None` until there is a way to Confluence.
    converter: Rc<RefCell<Option<Arc<Convert>>>>,
    /// How high each macro was, by its page and place, so that the text below it stays where it is
    /// when it comes back.
    heights: Rc<RefCell<HashMap<(u64, SharedString), Pixels>>>,
    /// Gets the labels of files, which don't come with those.
    files: Rc<RefCell<Option<Arc<dyn AskFiles>>>>,
}

impl Common {
    /// All pages use one [`Converter`], because it keeps two of the same macro apart.
    pub fn asks(&self, ask: WikiAsk) {
        let files = || Arc::new(ask.clone()) as Arc<dyn AskFiles>;
        self.files.borrow_mut().get_or_insert_with(files);
        self.converter.borrow_mut().get_or_insert_with(|| {
            let converter = Converter::new(ask);
            Arc::new(move |it, page, doc, copy, now| converter.convert(it, page, doc, copy, now))
        });
    }
}

/// What came out of a macro, ready to draw.
enum Ready {
    Text(Rc<[Block]>, Option<SharedString>),
    List(Pages),
    Table(Table),
    /// Action items.
    Tasks(Box<TaskTable>),
    People(People),
    Labels(LabelList),
    /// Of another page.
    Reused(Arc<Reused>, Rc<[Block]>),
    Contents(Contents),
    Search(SearchBox),
    Gallery(Gallery),
    Web(Web),
    /// With what a work item says about itself, when it goes to one that is in the copy.
    Link(Linked, Option<SharedString>),
    Chart(Box<chart::Drawn>),
    /// Work items of Jira.
    Work(Box<jira::Drawn>),
    /// A list of work items as the link that it also is, and whether it needs Jira itself.
    Card(Option<SharedString>, bool),
    /// With its first entries as a table.
    Database(Arc<macros::Inside>, Option<Rc<[Block]>>),
    /// A gadget of before, by its name.
    Gadget(SharedString),
    Problem(SharedString),
    /// Nothing to see, such as an anchor.
    Nothing,
    /// Only Confluence can say it.
    Ask,
}

impl Ready {
    fn of(out: Out) -> Ready {
        let spoken = out.spoken().map(SharedString::from);
        match out {
            Out::Pages(it) => Ready::List(it),
            Out::Table(it) => Ready::Table(it),
            Out::People(it) => Ready::People(it),
            Out::Labels(it) => Ready::Labels(it),
            Out::Contents(it) => Ready::Contents(it),
            Out::Search(it) => Ready::Search(it),
            Out::Gallery(it) => Ready::Gallery(it),
            Out::Web(it) => Ready::Web(it),
            Out::Link(it) => Ready::Link(it, None),
            Out::Chart(it) => Ready::Chart(Box::new(chart::Drawn::new(it))),
            Out::Gadget(name) => Ready::Gadget(name.into()),
            Out::Problem(why) => Ready::Problem(why.into()),
            Out::Ask => Ready::Ask,
            Out::Doc(blocks) if blocks.is_empty() => Ready::Nothing,
            Out::Own { value, .. } if value.is::<macros::Inside>() => {
                value.downcast().map_or(Ready::Nothing, database::ready)
            }
            Out::Own { value, .. } if value.is::<Reused>() => {
                value.downcast::<Reused>().map_or(Ready::Nothing, |it| {
                    let blocks = it.blocks.clone().into();
                    Ready::Reused(it, blocks)
                })
            }
            other => Ready::Text(other.plain().into(), spoken),
        }
    }
}

/// How far Confluence is with a macro.
#[derive(Clone, PartialEq)]
enum Asking {
    No,
    Waits,
    Busy,
    /// It asks again when someone wants that. `true` when it couldn't be reached: then it also does
    /// so once it can.
    Failed(SharedString, bool),
}

/// What Confluence made of a macro.
struct FromSite {
    blocks: Rc<[Block]>,
    kept: Kept,
}

/// One macro, however often it is on the page.
struct One {
    it: Macro,
    ready: Option<Rc<Ready>>,
    result: Option<Rc<FromSite>>,
    asking: Asking,
    /// The last answer was an error, also while it asks again.
    has_failed: bool,
    /// Something changed since it was worked out.
    is_stale: bool,
    /// It was near the view since then.
    is_near: bool,
}

/// Works out the macros of one page.
pub struct Works {
    page: u64,
    site: SiteUrl,
    me: String,
    copy: WikiCopy,
    jira: LocalCopy,
    common: Common,
    /// The text on the screen.
    doc: Option<Arc<Value>>,
    /// The address of the page.
    here: Option<Url>,
    all: Vec<One>,
    /// What this person may see changed since a number was given, so an answer from before could
    /// name something that is gone.
    round: usize,
    working: Option<Task<()>>,
    resting: Option<Task<()>>,
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    work: jira::Copy,
    /// What [`BoardArea::version`] was, and the spaces of Jira that were there.
    seen: (u64, BTreeSet<Arc<str>>),
    /// When one of those went. What Confluence said about work items before can name it.
    lost_at: Option<DateTime<Utc>>,
    resting_work: Option<Task<()>>,
    /// Databases whose entries don't come, and why.
    cant_open: HashMap<u64, Asked>,
    /// Then nothing comes, for no database.
    is_signed_out: bool,
    /// How often the connection came back. What didn't come then is asked for again.
    returns: usize,
    /// How far asking for the labels of files is.
    labels: HashMap<FilesOf, Labels>,
    reports: tasks::Reports,
    /// The sources of the synced blocks that show here, by the id in the copy, and whether something
    /// changed since.
    synced: HashMap<String, (Synced, bool)>,
    /// These are being looked up. One at a time for each, so the last answer is the newest.
    lookups: HashSet<String>,
}

/// Asking for the labels of the files of one page or space.
#[derive(Default)]
struct Labels {
    is_busy: bool,
    /// Asked for since the last change that Jirst knows of.
    is_fresh: bool,
    /// So many times in a row there was no answer, or one without all files.
    tries: u32,
    /// Until it may ask again.
    rests: Option<Task<()>>,
    /// Something needs them after that.
    is_wanted: bool,
}

/// What another thread needs to work out macros.
struct Job {
    page: u64,
    site: SiteUrl,
    doc: Option<Arc<Value>>,
    now: cql::Now,
    copy: Away,
    /// `None` until its work items are read.
    work: Option<jira::Away>,
    /// They can't be read, so there is nothing to wait for.
    has_no_work: bool,
    /// See [`Works`].
    lost_at: Option<DateTime<Utc>>,
    /// For the reports about action items.
    news: TaskNews,
}

/// What came out of one macro.
struct Answer {
    out: Out,
    found: Option<jira::Found>,
    tasks: Option<TaskTable>,
    kept: Option<Kept>,
    /// The copy of Jira couldn't be read, which says nothing about what is in it.
    is_unread: bool,
}

/// `None` waits for the work items of Jira.
type Done = Result<Option<Answer>, StoreError>;
/// Of several macros, with the address of the page, and [`macros::Around::labels_of`]. `None` when
/// there is no copy.
type AllDone = Result<Option<(Vec<Done>, Option<Url>, HashMap<FilesOf, bool>)>, StoreError>;
/// A place in the text: the block, and the id in it.
type Place = (Option<u64>, ElementId);

impl Job {
    fn run(mut self, macros: &[Macro]) -> AllDone {
        let work = self.work.take();
        self.copy.read(|store| {
            let doc = self.doc.as_deref();
            let around = macros::Around::new(self.page, doc, store, &self.now, &self.site);
            let outs = macros.iter().map(|it| macros::work_out(it, &around));
            let outs: Vec<_> = outs.collect();
            let asked = outs.iter().filter_map(|it| match it {
                Ok(Out::Work(asked)) => Some(asked),
                _ => None,
            });
            let asked: Vec<_> = asked.collect();
            let has_work = work.is_some();
            let found = match work {
                Some(work) if !asked.is_empty() => work.answer(&asked, &self.site),
                _ => Ok(Vec::new()),
            };
            let is_unread = found.is_err() || self.has_no_work;
            let mut found = found.unwrap_or_default().into_iter();
            let one = |(it, out): (&Macro, Result<Out, StoreError>)| -> Done {
                let mut out = out?;
                let mut tasks = None;
                match macros::task_report(it, &around)? {
                    Some(Ok(report)) => tasks = Some(report.table(&self.news, &around)?),
                    Some(Err(instead)) => out = instead,
                    None => {}
                }
                let mut answer = None;
                if matches!(out, Out::Work(_)) {
                    if !has_work && !self.has_no_work {
                        return Ok(None);
                    }
                    answer = found.next().flatten();
                }
                let asks = matches!(out, Out::Ask | Out::Work(_)) && answer.is_none();
                let kept = match doc.filter(|_| asks) {
                    Some(doc) => macros::kept(it, self.page, doc, store, self.now.at)?,
                    None => None,
                };
                Ok(Some(Answer {
                    is_unread: is_unread && matches!(out, Out::Work(_)),
                    out,
                    found: answer,
                    tasks,
                    // An old one can be about a space of Jira that this person lost since.
                    kept: kept.filter(|kept| {
                        let is_after = self.lost_at.is_none_or(|lost| kept.at > lost);
                        kept.is_fresh && is_after || !macros::is_about_work(it)
                    }),
                }))
            };
            let done = macros.iter().zip(outs).map(one).collect();
            let content = store.content(self.page)?;
            let space = content.as_ref().map(|it| store.space(it.space));
            let space = space.transpose()?.flatten();
            let here = content.zip(space);
            let here =
                here.and_then(|(it, space)| link_to(&self.site, &space.key, &it, None, None));
            Ok((done, here, around.labels_of()))
        })
    }

    /// Runs something else about the macros of this page, such as a search.
    fn ask(
        &self,
        ask: impl FnOnce(&macros::Around) -> Result<Out, StoreError>,
    ) -> Result<Option<Out>, StoreError> {
        self.copy.read(|store| {
            let doc = self.doc.as_deref();
            ask(&macros::Around::new(
                self.page, doc, store, &self.now, &self.site,
            ))
        })
    }
}

/// The spaces of Jira that have work items in the copy.
fn spaces(area: &BoardArea) -> BTreeSet<Arc<str>> {
    let index = area.index_outside_plans().into_iter();
    index.flat_map(|it| it.ids_in("project")).cloned().collect()
}

/// All words in these blocks, on one line.
fn words(blocks: &[Block]) -> String {
    let mut all = String::new();
    adf::each_part(blocks, &mut |part| {
        if let adf::Part::Text(_, text) = part {
            all += &adf::words(text);
            all.push(' ');
        }
    });
    all.split_whitespace().collect::<Vec<_>>().join(" ")
}

const UNREAD: &str = "Jirst couldn't read its copy of Confluence.";
const UNREAD_JIRA: &str = "Jirst couldn't read its copy of Jira.";

/// Whether trying again can solve it.
fn can_pass(why: &str) -> bool {
    [UNREAD, UNREAD_JIRA].contains(&why)
}

impl Works {
    fn job(&self) -> Job {
        let store = self.jira.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok().flatten());
        Job {
            page: self.page,
            site: self.site.clone(),
            doc: self.doc.clone(),
            now: cql::Now {
                at: Utc::now(),
                zone: zone.unwrap_or(Tz::UTC),
                me: self.me.clone(),
                week_start: None,
                space: None,
            },
            copy: self.copy.away(),
            work: None,
            has_no_work: false,
            lost_at: self.lost_at,
            news: self.reports.news.clone(),
        }
    }

    /// The same for these macros, with the work items of Jira when one is about those.
    fn job_for(&self, macros: &[Macro], cx: &App) -> Job {
        let mut job = self.job();
        if macros.iter().any(macros::is_about_work) {
            // A page shows what is so, and not what a plan would make of it.
            let area = self.area.read(cx);
            job.has_no_work = area.has_no_index();
            let index = area.index_outside_plans().cloned();
            job.work = index.map(|index| jira::Away {
                copy: self.work.clone(),
                index,
            });
        }
        job
    }

    /// Sync brought other work items, or someone changed one.
    fn hear_work(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let version = area.version();
        if area.has_no_index() {
            // What waits for the index goes to Confluence.
            let waits =
                |it: &&mut One| macros::is_about_work(&it.it) && it.ready.is_none() && !it.is_stale;
            let mut has_any = false;
            for one in self.all.iter_mut().filter(waits) {
                (one.is_stale, one.is_near) = (true, false);
                has_any = true;
            }
            if has_any {
                cx.notify();
            }
            return;
        }
        if version == self.seen.0 || area.index_outside_plans().is_none() {
            return;
        }
        let spaces = spaces(area);
        let lost = self.seen.1.difference(&spaces).next().is_some();
        self.seen = (version, spaces);
        if !self.synced.is_empty() {
            // A work item can have the source of one.
            match lost {
                true => {
                    self.round += 1;
                    self.synced.clear();
                }
                false => self.renew_synced(),
            }
            cx.notify();
        }
        let is_ours = |it: &One| macros::is_about_work(&it.it);
        if !self.all.iter().any(is_ours) {
            return;
        }
        if lost {
            // What Confluence made of a macro can name something of it.
            // ponytail: only an open page does this. On a closed one a result is an hour old at
            // most when it shows, see `Job::run`.
            self.round += 1;
            self.lost_at = Some(Utc::now());
            for one in self.all.iter_mut().filter(|it| is_ours(it)) {
                (one.result, one.ready) = (None, None);
                (one.is_stale, one.is_near) = (true, false);
            }
            let forget = self.copy.write(|store| store.forget_macros(), cx);
            forget.detach();
            return cx.notify();
        }
        // The first time they are there, someone waits for them.
        let waits = self.all.iter().any(|it| is_ours(it) && it.ready.is_none());
        if self.resting_work.is_none() {
            self.resting_work = Some(cx.spawn(async move |this, cx| {
                if !waits {
                    cx.background_executor().timer(REST).await;
                }
                let _ = this.update(cx, |this, cx| {
                    this.resting_work = None;
                    for one in &mut this.all {
                        if macros::is_about_work(&one.it) {
                            (one.is_stale, one.is_near) = (true, false);
                        }
                    }
                    cx.notify();
                });
            }));
        }
    }

    fn get(&self, it: &Macro) -> Option<&One> {
        self.all.iter().find(|one| one.it == *it)
    }

    /// A macro is near the view, so it has to be up to date.
    fn want(&mut self, it: &Macro, cx: &mut Context<Self>) {
        let at = self.all.iter().position(|one| one.it == *it);
        let at = at.unwrap_or_else(|| {
            self.all.push(One {
                it: it.clone(),
                ready: None,
                result: None,
                asking: Asking::No,
                has_failed: false,
                is_stale: true,
                is_near: false,
            });
            self.all.len() - 1
        });
        let one = &mut self.all[at];
        one.is_near = true;
        let ready = one.ready.clone();
        if one.is_stale {
            self.work(cx);
        }
        if let Some(Ready::Tasks(table)) = ready.as_deref() {
            self.ask_tasks(table, cx);
        }
        self.ask_next(cx);
    }

    /// Starts after this frame, so all macros that come into view go together.
    fn work(&mut self, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        self.working = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, cx| {
                    let stale = this.all.iter_mut().filter(|it| it.is_stale && it.is_near);
                    let macros: Vec<Macro> = stale
                        .map(|it| {
                            it.is_stale = false;
                            it.it.clone()
                        })
                        .collect();
                    if macros.is_empty() {
                        this.working = None;
                        return None;
                    }
                    let job = this.job_for(&macros, cx);
                    if macros.iter().any(tasks::is_report) {
                        this.reports.starts();
                    }
                    Some((macros, job, this.round))
                });
                let Ok(Some((macros, job, round))) = next else {
                    return;
                };
                let work = cx.background_spawn(async move { (job.run(&macros), macros) });
                let (done, macros) = work.await;
                let _ = this.update(cx, |this, cx| this.take(macros, done, round, cx));
            }
        }));
    }

    fn take(&mut self, macros: Vec<Macro>, done: AllDone, round: usize, cx: &mut Context<Self>) {
        let has_report = macros.iter().any(tasks::is_report);
        if round != self.round {
            self.reports.ends(!has_report);
            for one in self.all.iter_mut().filter(|it| macros.contains(&it.it)) {
                one.is_stale = true;
            }
            return cx.notify();
        }
        let done = match done {
            Ok(Some((done, here, labels))) => {
                self.here = here;
                for (of, lacks_some) in labels {
                    self.ask_labels(of, lacks_some, cx);
                }
                done
            }
            Ok(None) => return self.reports.ends(false),
            Err(_) => {
                let failed = |_: &Macro| Err(StoreError::Damaged);
                macros.iter().map(failed).collect()
            }
        };
        let mut waits = None;
        for (it, done) in macros.iter().zip(done) {
            let Some(one) = self.all.iter_mut().find(|one| one.it == *it) else {
                continue;
            };
            match done {
                // It is worked out when they are read, see `hear_work`.
                Ok(None) => {}
                // What is there stays.
                Ok(Some(it)) if it.is_unread && one.ready.is_some() => {}
                Ok(Some(Answer {
                    out,
                    found,
                    tasks,
                    kept,
                    is_unread,
                })) => {
                    let url = || {
                        one.it.params.raw["url"]
                            .as_str()
                            .map(|it| it.to_string().into())
                    };
                    let ready = match (out, found) {
                        _ if let Some(mut table) = tasks => {
                            waits = Some(std::mem::take(&mut table.waits));
                            Ready::Tasks(Box::new(table))
                        }
                        (_, Some(found)) => jira::Drawn::of(found),
                        (Out::Work(_), None) if is_unread && macros::is_work_list(&one.it) => {
                            Ready::Problem(UNREAD_JIRA.into())
                        }
                        // Confluence has no words for it, only a link.
                        (Out::Work(_), None) if macros::is_work_list(&one.it) => {
                            Ready::Card(url(), true)
                        }
                        (Out::Ask, _)
                            if macros::is_work_list(&one.it) || macros::is_database(&one.it) =>
                        {
                            Ready::Card(url(), false)
                        }
                        (Out::Work(_), None) => Ready::Ask,
                        (Out::Link(it), _) => {
                            let about = match &it.to {
                                LinkTo::Item(key) => links::about_item(&self.jira, key),
                                _ => None,
                            };
                            Ready::Link(it, about)
                        }
                        (out, _) => Ready::of(out),
                    };
                    let has_to_ask = matches!(ready, Ready::Ask)
                        && kept.as_ref().is_none_or(|it| !it.is_fresh)
                        && one.asking == Asking::No;
                    one.ready = Some(Rc::new(ready));
                    one.result = kept.map(FromSite::new);
                    if has_to_ask {
                        one.asking = Asking::Waits;
                    }
                }
                // What is there stays.
                Err(_) if one.ready.is_some() => {}
                Err(_) => one.ready = Some(Rc::new(Ready::Problem(UNREAD.into()))),
            }
        }
        if has_report {
            self.reports.ends(waits.is_some());
        }
        if let Some(waits) = waits {
            self.reports.settle(waits);
        }
        self.ask_next(cx);
        cx.notify();
    }

    /// Gets the labels of these files, and works out what shows them again. `lacks_some` when the
    /// copy doesn't have those of all files.
    fn ask_labels(&mut self, of: FilesOf, lacks_some: bool, cx: &mut Context<Self>) {
        let state = self.labels.entry(of).or_default();
        if state.is_fresh && !lacks_some {
            if !state.is_busy {
                (state.tries, state.rests) = (0, None);
            }
            return;
        }
        if state.is_busy || state.rests.is_some() || state.tries >= LABEL_TRIES {
            state.is_wanted = true;
            return;
        }
        let whose = match of {
            FilesOf::Page(page) if is_new(page) => return,
            FilesOf::Page(page) => Ok(page),
            FilesOf::Space(space) => {
                let space = self.copy.read(|store| store.space(space));
                let Some(space) = space.ok().flatten().flatten() else {
                    return;
                };
                Err(space.key)
            }
        };
        let Some(ask) = self.common.files.borrow().clone() else {
            return;
        };
        (state.is_busy, state.is_fresh, state.is_wanted) = (true, true, false);
        let asking = cx.background_spawn(async move {
            let whose = whose.as_ref().map(|it| *it).map_err(|it| &**it);
            ask.labels(whose)
        });
        cx.spawn(async move |this, cx| {
            let done = match asking.await {
                Ok(labels) => {
                    let writing = this.update(cx, |this, cx| {
                        let act =
                            move |store: &mut Store| store.put_file_labels(&labels, Utc::now());
                        this.copy.write(act, cx)
                    });
                    let Ok(writing) = writing else { return };
                    match writing.await {
                        Some(Ok(())) => Ok(()),
                        _ => Err(Duration::ZERO),
                    }
                }
                Err(Asked::SlowDown { wait }) => Err(wait),
                Err(_) => Err(Duration::ZERO),
            };
            let _ = this.update(cx, |this, cx| this.labels_came(of, done, cx));
        })
        .detach();
    }

    /// `Err` has how long Confluence wants to rest at least.
    fn labels_came(&mut self, of: FilesOf, done: Result<(), Duration>, cx: &mut Context<Self>) {
        let state = self.labels.entry(of).or_default();
        state.is_busy = false;
        // Something changed while it was asked, so that is asked right away.
        let is_old = done.is_ok() && !state.is_fresh;
        if !is_old {
            // An answer can lack a new file too, because the search of Confluence is behind.
            state.tries += 1;
            (state.is_fresh, state.is_wanted) = (done.is_ok(), done.is_err());
            let least = done.err().unwrap_or_default();
            let wait = (LABEL_REST * 2_u32.pow(state.tries.min(LABEL_TRIES) - 1)).max(least);
            state.rests = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    let state = this.labels.entry(of).or_default();
                    state.rests = None;
                    if std::mem::take(&mut state.is_wanted) {
                        this.renew(cx);
                    }
                });
            }));
        }
        if done.is_ok() {
            self.renew(cx);
        }
    }

    /// Labels can be different by now, and nobody said so.
    fn labels_again(&mut self, cx: &mut Context<Self>) {
        for state in self.labels.values_mut() {
            (state.is_fresh, state.tries, state.rests) = (false, 0, None);
        }
        if self.has_files() {
            self.renew(cx);
        }
    }

    fn has_files(&self) -> bool {
        self.all.iter().any(|it| macros::is_about_files(&it.it))
    }

    /// Has Confluence work out the next ones that are near the view.
    fn ask_next(&mut self, cx: &mut Context<Self>) {
        let busy = self.all.iter().filter(|it| it.asking == Asking::Busy);
        let free = AT_ONCE.saturating_sub(busy.count());
        let next: Vec<Macro> = self
            .all
            .iter_mut()
            .filter(|it| it.asking == Asking::Waits && it.is_near)
            .take(free)
            .map(|it| {
                it.asking = Asking::Busy;
                it.it.clone()
            })
            .collect();
        for it in next {
            self.ask(it, cx);
        }
    }

    fn ask(&mut self, it: Macro, cx: &mut Context<Self>) {
        let converter = self.common.converter.borrow().clone();
        let (job, round) = (self.job(), self.round);
        cx.spawn(async move |this, cx| {
            let asked = it.clone();
            let work = cx.background_spawn(async move {
                let converter = converter.ok_or(NoResult::Asked(Asked::Offline))?;
                let doc = job.doc.as_deref().ok_or(NoResult::Changed)?;
                let mut copy = job.copy.clone();
                converter(&asked, job.page, doc, &mut copy, job.now.at)
            });
            let answer = work.await;
            let _ = this.update(cx, |this, cx| {
                let round_now = this.round;
                let Some(one) = this.all.iter_mut().find(|one| one.it == it) else {
                    return;
                };
                one.asking = match answer {
                    // It can name what this person lost in the meantime.
                    _ if round != round_now => {
                        one.is_stale = true;
                        Asking::No
                    }
                    Ok(kept) => {
                        one.result = Some(FromSite::new(kept));
                        one.has_failed = false;
                        Asking::No
                    }
                    Err(error) => {
                        let is_away = matches!(
                            error,
                            NoResult::Asked(Asked::Offline | Asked::SlowDown { .. })
                        );
                        one.has_failed = true;
                        Asking::Failed(error.to_string().into(), is_away)
                    }
                };
                this.ask_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn try_again(&mut self, it: &Macro, cx: &mut Context<Self>) {
        if let Some(one) = self.all.iter_mut().find(|one| one.it == *it) {
            match one.ready.as_deref() {
                Some(Ready::Ask) => one.asking = Asking::Waits,
                // Jirst does it itself.
                _ => one.is_stale = true,
            }
        }
        if self.get(it).is_some_and(|it| it.is_stale) {
            self.work(cx);
        }
        self.ask_next(cx);
        cx.notify();
    }

    fn set_text(&mut self, doc: Option<Arc<Value>>, cx: &mut Context<Self>) {
        self.doc = doc;
        self.renew(cx);
    }

    /// Everything can be different, but what shows stays until then.
    fn renew(&mut self, cx: &mut Context<Self>) {
        for one in &mut self.all {
            (one.is_stale, one.is_near) = (true, false);
        }
        self.renew_synced();
        self.resting = None;
        cx.notify();
    }

    fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        if let WikiEvent::Changed(ids) = event {
            self.cant_open.retain(|id, _| !ids.contains(id));
            // It can have new files. One in a space shows by itself that its labels aren't known.
            for id in ids {
                if let Some(state) = self.labels.get_mut(&FilesOf::Page(*id)) {
                    if state.is_fresh {
                        (state.tries, state.rests) = (0, None);
                    }
                    state.is_fresh = false;
                }
            }
        }
        if matches!(event, WikiEvent::Edits | WikiEvent::Tasks) {
            self.ticks_changed(cx);
        }
        match event {
            // Nothing of it stays on the screen.
            WikiEvent::Gone(_) | WikiEvent::Unreadable { .. } => {
                self.round += 1;
                self.reports.forget();
                self.synced.clear();
                for one in &mut self.all {
                    one.result = None;
                    // Someone can be typing in a box, which shows nothing of the copy by itself.
                    one.ready.take_if(|it| !matches!(**it, Ready::Search(_)));
                }
                self.renew(cx);
            }
            WikiEvent::SignIn => {
                self.is_signed_out = true;
                cx.notify();
            }
            WikiEvent::CantOpen(id, why) => {
                self.cant_open.insert(*id, why.clone());
                cx.notify();
            }
            // Such as a new file of this person, or another name for one.
            WikiEvent::Edits if !self.has_files() => {}
            WikiEvent::Edits
            | WikiEvent::Tree(_)
            | WikiEvent::Changed(_)
            | WikiEvent::Spaces
            | WikiEvent::People
            | WikiEvent::ExtrasComplete => {
                let has_any = !self.all.is_empty() || !self.synced.is_empty();
                if self.resting.is_none() && has_any {
                    self.resting = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(REST).await;
                        let _ = this.update(cx, |this, cx| this.renew(cx));
                    }));
                }
            }
            // The connection is back.
            WikiEvent::Problem(None) => {
                self.reports.is_back();
                self.cant_open.clear();
                self.returns += 1;
                self.labels_again(cx);
                for one in &mut self.all {
                    if matches!(one.asking, Asking::Failed(_, true)) {
                        one.asking = Asking::Waits;
                    }
                }
                cx.notify();
            }
            _ => {}
        }
    }
}

impl FromSite {
    fn new(mut kept: Kept) -> Rc<FromSite> {
        let blocks = std::mem::take(&mut kept.blocks).into();
        Rc::new(FromSite { blocks, kept })
    }
}

/// The macros of one page: gives the text a view for each of them.
pub struct PageMacros {
    site: SiteUrl,
    works: Entity<Works>,
    seats: RefCell<HashMap<Place, Entity<MacroView>>>,
}

impl PageMacros {
    pub fn new(page: u64, shell: &Shell, weak: &WeakEntity<Shell>, cx: &mut App) -> PageMacros {
        let session = shell.session();
        let area = shell.board_area.clone();
        let works = Works {
            page,
            site: session.credentials.site.clone(),
            me: session.account.account_id.clone(),
            copy: shell.wiki.copy.clone(),
            jira: shell.copy.clone(),
            common: shell.wiki.macros.clone(),
            doc: None,
            here: None,
            all: Vec::new(),
            round: 0,
            working: None,
            cant_open: HashMap::new(),
            is_signed_out: shell.wiki.is_signed_out,
            returns: 0,
            labels: HashMap::new(),
            reports: tasks::Reports::default(),
            synced: HashMap::new(),
            lookups: HashSet::new(),
            resting: None,
            shell: weak.clone(),
            area: area.clone(),
            work: jira::Copy::new(shell),
            seen: (area.read(cx).version(), spaces(area.read(cx))),
            lost_at: None,
            resting_work: None,
        };
        PageMacros {
            site: session.credentials.site.clone(),
            works: cx.new(|cx| {
                cx.observe(&area, |this: &mut Works, _, cx| this.hear_work(cx))
                    .detach();
                works
            }),
            seats: RefCell::default(),
        }
    }

    /// The page is on the screen again. Nothing told it about labels of files in the meantime.
    pub fn shown(&self, cx: &mut App) {
        self.works.update(cx, |works, cx| works.labels_again(cx));
    }

    /// There is another text on the screen. Without one, nothing of it stays.
    pub fn set_text(&self, doc: Option<&Value>, cx: &mut App) {
        if doc.is_none() {
            self.seats.borrow_mut().clear();
            self.works.update(cx, |works, _| {
                works.round += 1;
                works.all.clear();
                works.reports.forget();
                works.synced.clear();
            });
        }
        let doc = doc.cloned().map(Arc::new);
        self.works.update(cx, |works, cx| works.set_text(doc, cx));
    }

    /// Confluence has the page now, by this id.
    pub fn is_made(&self, id: u64, cx: &mut App) {
        self.works.update(cx, |works, _| works.page = id);
    }

    /// The page is closed. The views hold what holds them.
    pub fn close(&self) {
        self.seats.borrow_mut().clear();
    }

    /// The work items that have to do with this page, or which copy can't be read. `None` while
    /// there is no text, and while those of Jira aren't read.
    pub fn work_items(&self, cx: &App) -> Option<Task<Result<Found, &'static str>>> {
        let works = self.works.read(cx);
        let index = works.area.read(cx).index_outside_plans().cloned()?;
        let (job, copy, doc) = (works.job(), works.work.clone(), works.doc.clone()?);
        Some(cx.background_spawn(async move {
            let out = job.copy.read(|store| {
                let around = macros::Around::new(job.page, Some(&doc), store, &job.now, &job.site);
                let all = macros_in(&doc).into_iter();
                all.map(|it| macros::work_out(&it, &around)).collect()
            });
            // A copy that is closed says nothing about the page.
            let out: Vec<Out> = out.ok().flatten().ok_or(UNREAD)?;
            let away = jira::Away { copy, index };
            let found = away.read(|here, _| {
                let all = work_of(job.page, &doc, &out, here, &job.site)?;
                jira_work::read(all, here, &job.site)
            });
            found.map_err(|_| UNREAD_JIRA)
        }))
    }

    pub fn hear(&self, event: &WikiEvent, cx: &mut App) {
        self.works.update(cx, |works, cx| works.hear(event, cx));
    }

    fn seat(&self, one: &Macro, seat: &Seat, part: Part, cx: &mut App) -> Entity<MacroView> {
        let (block, id) = &seat.id;
        let id = match part {
            Part::Below => ElementId::from((id.clone(), "below")),
            _ => id.clone(),
        };
        let key = (*block, id);
        let known = self.seats.borrow().get(&key).cloned();
        if let Some(view) = known {
            if view.read(cx).one != *one {
                view.update(cx, |view, _| view.is_now(one));
            }
            return view;
        }
        // Short, because it is also in the keys of the macros in it.
        let name = SharedString::from(format!("{:x}", hash(&key)));
        let (works, around) = (self.works.clone(), seat.around.clone());
        let view = cx.new(|cx| MacroView::new(one, part, name, works, around, cx));
        self.seats.borrow_mut().insert(key, view.clone());
        view
    }
}

fn hash(key: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// Which macros have a text that is text of the page itself, so it can be selected, commented on
/// and gone to.
fn is_text(one: &Macro) -> bool {
    matches!(&*one.key, "excerpt" | "details")
}

/// The writer wants this only to show on other pages.
fn is_hidden(one: &Macro) -> bool {
    is_text(one) && one.params.get("hidden").is_some_and(|it| it == "true")
}

impl Macros for PageMacros {
    fn view(&self, one: &Macro, seat: Seat, _: &mut Window, cx: &mut App) -> Option<Shown> {
        if one.anchor().is_some() || one.key.is_empty() {
            // The page knows what to do with these.
            return None;
        }
        if is_hidden(one) {
            return Some(Shown::Whole(div().into_any_element()));
        }
        if is_text(one) {
            return Some(Shown::Around(None, None));
        }
        let mut part = |part| self.seat(one, &seat, part, cx).into_any_element();
        if one.key == "toc-zone" {
            let above = part(Part::Above);
            return Some(Shown::Around(Some(above), Some(part(Part::Below))));
        }
        let whole = part(Part::Whole);
        // Until Confluence has something better, what is in it can be read.
        let has_text = one.bodies.iter().any(|it| !it.is_empty());
        let works = self.works.read(cx);
        let waits = works.get(one).is_some_and(|it| {
            matches!(it.ready.as_deref(), Some(Ready::Ask))
                && it.result.as_ref().is_none_or(|it| it.kept.is_unknown)
        });
        match has_text && waits {
            true => Some(Shown::Around(Some(whole), None)),
            false => Some(Shown::Whole(whole)),
        }
    }

    fn near(&self, one: &Macro, cx: &mut App) {
        if one.anchor().is_none() && !is_text(one) {
            self.works.update(cx, |works, cx| works.want(one, cx));
        }
    }

    fn card(&self, url: &str, embed: bool) -> Option<Macro> {
        let database = macros::database_of(url, &self.site);
        database.or_else(|| macros::link_of(url, embed, &self.site))
    }

    fn is_block(&self, one: &Macro, cx: &App) -> bool {
        let ready = self
            .works
            .read(cx)
            .get(one)
            .and_then(|it| it.ready.as_deref());
        matches!(ready, Some(Ready::People(_) | Ready::Reused(..)))
    }

    fn inline(&self, one: &Macro, cx: &App) -> Option<Vec<Inline>> {
        let one = self.works.read(cx).get(one)?;
        let blocks = match one.ready.as_deref()? {
            Ready::Text(blocks, _) => blocks,
            Ready::Reused(it, blocks) if !it.framed => blocks,
            // Such as a picture of someone, which is their name here.
            Ready::People(it) => {
                let names = it.people.iter().map(|it| it.who.words());
                let names = names.collect::<Vec<_>>().join(", ");
                return Some(vec![Inline::Text {
                    text: names,
                    marks: Default::default(),
                }]);
            }
            Ready::Ask => &one.result.as_ref().filter(|it| !it.kept.is_unknown)?.blocks,
            Ready::Nothing => return Some(Vec::new()),
            _ => return None,
        };
        // In a line there is only room for a line.
        match &blocks[..] {
            [Block::Paragraph { text, .. }] => Some(text.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    /// Of a zone with contents above and below its text.
    Above,
    Below,
}

/// A macro in one place of the text, with what someone did there.
pub struct MacroView {
    /// As it is in the text.
    one: Macro,
    /// The same with other choices, such as a longer list.
    shown: Option<Macro>,
    part: Part,
    /// Of its place, to remember its height by.
    name: SharedString,
    works: Entity<Works>,
    around: Rc<Around>,
    list: lists::ListPart,
    tree: tree::TreePart,
    table: table::TablePart,
    labels: Rows,
    gallery: files::GalleryPart,
    search: Option<search::SearchPart>,
    chart: chart::ChartPart,
    work: Option<jira::WorkPart>,
    /// Sync was asked for the entries of this database, and what [`Works`] had in `returns`.
    asked_for: Option<(u64, usize)>,
    /// Where the focus goes when "Try again" isn't there any more.
    again: FocusHandle,
    browser: FocusHandle,
    /// Has the focus after "Try again" when Jirst worked it out itself. Tab goes on in it.
    whole: Option<FocusHandle>,
    /// What was drawn last, for while a longer list is worked out.
    last: Option<Rc<Ready>>,
    /// See [`Works`].
    round: usize,
    height: Rc<Cell<Pixels>>,
    _changes: Subscription,
}

impl MacroView {
    fn new(
        one: &Macro,
        part: Part,
        name: SharedString,
        works: Entity<Works>,
        around: Rc<Around>,
        cx: &mut Context<Self>,
    ) -> MacroView {
        MacroView {
            one: one.clone(),
            shown: None,
            part,
            name,
            around,
            list: lists::ListPart::default(),
            tree: tree::TreePart::new(cx),
            table: table::TablePart::default(),
            labels: Rows::default(),
            gallery: files::GalleryPart::default(),
            search: None,
            chart: chart::ChartPart::new(cx),
            work: None,
            asked_for: None,
            again: cx.focus_handle(),
            browser: cx.focus_handle(),
            whole: None,
            last: None,
            height: Rc::default(),
            round: 0,
            _changes: cx.observe(&works, |_, _, cx| cx.notify()),
            works,
        }
    }

    /// Someone changed the macro in the text.
    fn is_now(&mut self, one: &Macro) {
        self.one = one.clone();
        self.shown = None;
        self.last = None;
        self.search = None;
        self.chart.as_table = false;
        self.work = None;
        (self.list, self.table, self.gallery) = Default::default();
        self.tree.start_again();
    }

    /// Shows the macro with other choices.
    fn show(&mut self, other: Option<Macro>, cx: &mut Context<Self>) {
        self.shown = other;
        cx.notify();
    }

    fn effective(&self) -> &Macro {
        self.shown.as_ref().unwrap_or(&self.one)
    }

    /// Ordinary text in a macro. Macros in it are told apart by this id, so the place of this one is
    /// part of it.
    fn text(&self, id: impl Into<ElementId>, blocks: Rc<[Block]>) -> RichText {
        let id = format!("{} {:?}", self.name, id.into());
        RichText::new(SharedString::from(id), blocks, self.around.clone())
    }

    /// Why there is less than someone expects.
    fn note(&self, id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
        let text = text.into();
        div()
            .id(id)
            .role(Role::Note)
            .aria_label(text.clone())
            .test_support()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(text)
            .into_any_element()
    }

    fn problem(&self, why: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let again = can_pass(why).then(|| {
            fallback::again_button(cx)
                .track_focus(&self.again)
                .on_click(cx.listener(|this, _, _, cx| this.try_again(cx)))
        });
        h_flex()
            .id("macro-problem")
            .role(Role::Group)
            .aria_label(why.clone())
            .test_support()
            .items_start()
            .gap_2()
            .text_sm()
            .text_color(muted)
            .child(Icon::new(IconName::Info).size_4().mt_0p5().flex_shrink_0())
            .child(div().min_w_0().child(why.clone()))
            .children(again)
            .into_any_element()
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        let one = self.effective().clone();
        self.works.update(cx, |works, cx| works.try_again(&one, cx));
    }
}

impl Render for MacroView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let one = self.effective().clone();
        if one.key == "create-from-template" {
            return self.draw_maker(&one, cx);
        }
        self.works.update(cx, |works, cx| works.want(&one, cx));
        let works = self.works.read(cx);
        let page = works.page;
        let heights = works.common.heights.clone();
        // Something is gone, and what was drawn can name it.
        if std::mem::replace(&mut self.round, works.round) != works.round {
            self.last.take_if(|it| !matches!(**it, Ready::Search(_)));
            self.forget_results();
            self.work = None;
        }
        let state = works.get(&one);
        let ready = state.and_then(|it| it.ready.clone());
        if ready.is_some() {
            self.last = ready;
        }
        let waits = state.is_none_or(|it| {
            let has_answer = it.result.is_some() || matches!(it.asking, Asking::Failed(..));
            matches!(it.ready.as_deref(), Some(Ready::Ask)) && !has_answer
        });
        let is_there = self.last.is_some() && !waits;
        let drawn = match self.last.clone() {
            None => {
                let line = Skeleton::new().h(px(12.)).w(px(240.)).max_w_full();
                div().py_1().child(line).into_any_element()
            }
            Some(ready) => match &*ready {
                Ready::Text(blocks, spoken) => {
                    let text = self.text("macro-text", blocks.clone());
                    div()
                        .id("macro")
                        .when_some(spoken.clone(), |it, spoken| {
                            it.role(Role::Group).aria_label(spoken)
                        })
                        .child(text)
                        .into_any_element()
                }
                Ready::List(pages) => self.draw_list(&ready, pages, window, cx),
                Ready::Table(table) => self.draw_table(&ready, table, cx),
                Ready::Tasks(it) => self.draw_tasks(&ready, it, cx),
                Ready::People(it) => self.draw_people(it, cx),
                Ready::Labels(it) => self.draw_labels(it, cx),
                Ready::Reused(it, blocks) => self.draw_reused(it, blocks, cx),
                Ready::Contents(contents) => self.draw_contents(contents, cx),
                Ready::Search(it) => self.draw_search(it, window, cx),
                Ready::Gallery(it) => self.draw_gallery(it, window, cx),
                Ready::Web(it) => self.draw_web(it, cx),
                Ready::Link(it, about) => self.draw_link(it, about.as_ref(), cx),
                Ready::Chart(it) => self.draw_chart(&ready, it, cx),
                Ready::Work(it) => self.draw_work(&ready, it, window, cx),
                Ready::Card(url, needs_jira) => self.draw_card(url.as_ref(), *needs_jira, cx),
                Ready::Database(it, rows) => self.draw_database(it, rows.as_ref(), cx),
                Ready::Gadget(called) => self.draw_gadget(called, cx),
                Ready::Problem(why) => self.problem(why, cx),
                Ready::Nothing => div().into_any_element(),
                Ready::Ask => self.draw_fallback(window, cx),
            },
        };
        let has_again = match self.last.as_deref() {
            Some(Ready::Problem(why)) => can_pass(why),
            Some(Ready::Ask) => true,
            Some(Ready::Tasks(it)) => self.has_trouble(it, cx),
            _ => false,
        };
        if !has_again && self.again.is_focused(window) {
            let whole = cx.focus_handle();
            self.whole = Some(whole.clone());
            cx.defer_in(window, move |_, window, cx| whole.focus(window, cx));
        }
        let key = (page, self.name.clone());
        // Until it is there, it takes the room that it had.
        let was = heights.borrow().get(&key).copied();
        let height = self.height.clone();
        v_flex()
            .id("macro-room")
            .test_support()
            .when_some(self.whole.as_ref(), |room, whole| room.track_focus(whole))
            .w_full()
            .min_w_0()
            .when_some(was.filter(|_| !is_there), |room, was| room.min_h(was))
            .when(self.last.is_none(), |room| {
                room.role(Role::Status).aria_label("Working out a macro")
            })
            .on_prepaint(move |bounds, _, _| {
                if is_there && height.replace(bounds.size.height) != bounds.size.height {
                    heights.borrow_mut().insert(key.clone(), bounds.size.height);
                }
            })
            .child(drawn)
            .into_any_element()
    }
}
