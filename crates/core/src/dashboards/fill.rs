//! What a gadget shows. All numbers come from the reports and queries that the rest of Jirst uses.

use std::{
    collections::{HashMap, HashSet},
    panic::resume_unwind,
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::Value;

use super::{BubbleSize, GadgetKind, MarkedVersions, Scale, Setup, SortBy, Text, WhichTime};
use crate::{
    adf,
    board::{Answer, BoardSettings, Sprint},
    editor::from_html,
    edits::Person,
    facts::{Fact, Index, Named},
    jql::{Names, Query, both, parse, quote, write},
    log::{Entry, Logged, Past},
    model::RefKind,
    query::{AnsweredBy, Results, SYSTEM_FILTERS, for_jira, is_history, run},
    reports::{
        About, Days, Lookup, Measure, Missing, Source,
        count::{Grid, Slice, by_field, by_two},
        insights::attention,
        items_of, measures,
        over_time::{self, Ages, Bar, CreatedResolved, InStatus, Period},
        sprint::{SprintReport, sprint},
        time::{Load, Time, workload},
    },
    store::{Store, StoreError, Viewed},
};

/// Jira's own order, for as long as nobody chose one.
pub(super) const ORDER: SortBy = SortBy {
    count: false,
    descending: false,
};
const ROWS: u16 = 10;
const DAYS: u16 = 30;
const COLUMNS: [&str; 4] = ["issuetype", "issuekey", "priority", "summary"];
/// How many work items the activity stream reads at a time.
const AT_ONCE: usize = 50;
/// How much of a comment the activity stream has.
const START: usize = 300;

/// What there is to look at.
#[derive(Clone, Copy)]
pub struct Here<'a> {
    pub store: &'a Store,
    pub index: &'a Index,
    pub names: &'a Names,
    pub days: &'a Days,
    pub now: DateTime<Utc>,
    /// What Jira said about the queries that it refused, by the text of [`for_jira`].
    pub refused: &'a HashMap<String, String>,
    pub shared: &'a Shared,
}

/// What several gadgets of a dashboard need. A history can be of more work items than someone asks
/// for. Give each time it is filled its own, because it doesn't notice that something changed.
#[derive(Default)]
pub struct Shared(Mutex<HashMap<Vec<u64>, Loaded>>);

/// Whoever needs it first loads it, and the others wait for that.
type Loaded = Arc<Mutex<Option<Arc<Past>>>>;

impl Shared {
    pub(super) fn past(
        &self,
        store: &Store,
        index: &Index,
        items: &[u64],
    ) -> Result<Arc<Past>, StoreError> {
        // Gadgets with nearly all work are about nearly the same, so that is loaded once.
        let mut key = match items.len() * 2 > index.iter().count() {
            true => index.iter().map(|it| it.id).collect(),
            false => items.to_vec(),
        };
        key.sort_unstable();
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let one = all.entry(key.clone()).or_default().clone();
        drop(all);
        let mut one = one.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(past) = &*one {
            return Ok(past.clone());
        }
        let past = Arc::new(Past::load(store, index, &key)?);
        *one = Some(past.clone());
        Ok(past)
    }
}

/// What a gadget shows, with what someone should know about it.
#[derive(PartialEq)]
pub struct Content {
    pub filled: Filled,
    /// The query that it is about, together with that of a slice.
    pub jql: Option<String>,
    /// `None` when it isn't about a query.
    pub by: Option<AnsweredBy>,
    pub missing: Missing,
    /// `false` when Jira found more than these.
    pub complete: bool,
    /// As in [`Results`].
    pub only_copied_spaces: bool,
}

/// One for each shape. Which one belongs to a kind doesn't change.
#[derive(PartialEq)]
pub enum Filled {
    Table {
        results: Results,
        /// How many to show at once.
        rows: usize,
        /// The ids of fields.
        columns: Vec<String>,
    },
    Filters(Vec<StarredFilter>),
    /// A name and a query.
    Links(&'static [(&'static str, &'static str)]),
    Spaces(Vec<SpaceRow>),
    Text {
        document: Value,
        /// Something in it can only be seen in Jira.
        left_out: bool,
    },
    /// The newest first.
    Activity(Vec<Activity>),
    Slices {
        slices: Vec<Slice>,
        /// Each work item once. The shares are of this number.
        total: usize,
    },
    /// The first to come out first.
    Versions(Vec<VersionDue>),
    /// Of every month.
    Calendar {
        items: Vec<(NaiveDate, u64)>,
        versions: Vec<VersionOn>,
    },
    Grid {
        grid: Grid,
        rows: usize,
        totals: bool,
    },
    Loads {
        loads: Vec<Load>,
        which: WhichTime,
        /// Each work item once. The shares are of this time.
        whole: f64,
        /// How many have no such time.
        without: usize,
    },
    CreatedResolved {
        chart: CreatedResolved,
        trend: bool,
    },
    /// Per period what is open now, and what is resolved.
    RecentlyCreated(Vec<(DateTime<Utc>, Vec<u64>, Vec<u64>)>),
    Ages(Ages),
    Bars(Vec<Bar>),
    InStatus {
        what: InStatus,
        /// The ids that the numbers of each period belong to.
        statuses: Vec<String>,
        /// The work items that were resolved in each, and the averages.
        periods: Vec<(DateTime<Utc>, Vec<u64>, Vec<f64>)>,
    },
    Bubbles {
        all: Vec<Bubble>,
        size: BubbleSize,
        scale: Scale,
    },
    Burndown {
        sprint: Sprint,
        report: Box<SprintReport>,
        measure: Measure,
        /// What the screen calls that.
        by: String,
    },
    DaysLeft {
        sprint: Sprint,
        left: Left,
    },
    Health {
        sprint: Sprint,
        health: Health,
    },
    /// It has nothing to show.
    Nothing,
    Problem(Problem),
}

/// Why a gadget shows nothing. The others on the dashboard don't notice.
#[derive(Clone, PartialEq, Eq)]
pub enum Problem {
    /// It isn't shared with this person, or it is gone. Jira doesn't tell which.
    FilterNotShared,
    Gone(RefKind),
    /// With what to ask, as in [`crate::query::ask_jira`].
    NeedsJira {
        jql: String,
    },
    /// In Jira's words.
    Refused(String),
    /// None of the history is here yet, of this many work items.
    HistoryComing(usize),
    /// Sync is still getting the board.
    BoardComing,
    NoSprint,
    /// More than one is active: the id and name of each.
    WhichSprint(Vec<(u64, String)>),
    /// Someone still has to choose.
    NotSetUp,
    /// Something in the local copy that it needs is damaged.
    Unreadable,
}

/// The first day comes first.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VersionOn {
    pub day: NaiveDate,
    pub name: String,
    pub id: String,
    pub space: String,
}

#[derive(PartialEq)]
pub struct StarredFilter {
    pub id: String,
    pub name: String,
    pub jql: String,
    /// `None` when nobody wants to know.
    pub count: Option<Result<Count, Problem>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub items: usize,
    /// `false` when there are more.
    pub complete: bool,
    /// As in [`Results`].
    pub only_copied_spaces: bool,
}

#[derive(PartialEq)]
pub struct SpaceRow {
    pub id: String,
    pub key: String,
    pub name: String,
    pub lead: Option<Person>,
    /// The id of its first one.
    pub board: Option<String>,
    pub has_versions: bool,
}

/// What one person did to one work item at one moment.
#[derive(PartialEq)]
pub struct Activity {
    pub item: u64,
    pub who: Option<Arc<Person>>,
    pub at: DateTime<Utc>,
    pub did: Did,
}

#[derive(PartialEq)]
pub enum Did {
    Created,
    /// With the start of the text.
    Commented(String),
    Changed(Vec<Entry>),
}

#[derive(PartialEq)]
pub struct VersionDue {
    pub id: String,
    pub name: String,
    /// Its id.
    pub space: String,
    pub day: NaiveDate,
    pub resolved: usize,
    pub all: usize,
}

/// An open work item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bubble {
    pub item: u64,
    /// How long it is open.
    pub days: f64,
    pub comments: usize,
    /// How many wrote those.
    pub people: usize,
    pub votes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// Working days, with today.
    Days(usize),
    /// How many days ago it ended.
    Ended(usize),
}

#[derive(PartialEq)]
pub struct Health {
    /// The part of its working days that is over, from 0 to 1.
    pub time_gone: Option<f64>,
    pub done: f64,
    pub scope: f64,
    /// What `done` and `scope` count.
    pub measure: Measure,
    /// What the screen calls that.
    pub by: String,
    /// What came in since the start less what went, as a part of the commitment. `None` when that
    /// was nothing.
    pub scope_change: Option<f64>,
    pub flagged: Vec<u64>,
    /// They are open, and wait for other work.
    pub blocked: Vec<u64>,
    /// Empty when nobody wants to see them.
    pub assignees: Vec<Named>,
}

enum Stop {
    Problem(Problem),
    Store(StoreError),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Stop {
        Stop::Store(error)
    }
}

impl From<Problem> for Stop {
    fn from(problem: Problem) -> Stop {
        Stop::Problem(problem)
    }
}

/// Works out what a gadget shows from the local copy, without asking Jira anything. Reads the
/// store, so call it on a background thread.
pub fn fill(kind: &GadgetKind, setup: &Setup, here: Here) -> Result<Content, StoreError> {
    let mut content = Content {
        filled: Filled::Nothing,
        jql: None,
        by: None,
        missing: Missing::default(),
        complete: true,
        only_copied_spaces: false,
    };
    let mut filler = Filler {
        here,
        setup,
        content: &mut content,
    };
    let filled = match kind.missing(setup).is_empty() {
        true => filler.fill(kind.id),
        false => Err(Problem::NotSetUp.into()),
    };
    content.filled = match filled {
        Ok(filled) => filled,
        Err(Stop::Problem(problem)) => Filled::Problem(problem),
        // SQLite also says it about one record, such as one with broken JSON.
        Err(Stop::Store(StoreError::Damaged | StoreError::Sqlite(_))) => {
            Filled::Problem(Problem::Unreadable)
        }
        Err(Stop::Store(error)) => return Err(error),
    };
    Ok(content)
}

struct Filler<'a> {
    here: Here<'a>,
    setup: &'a Setup,
    content: &'a mut Content,
}

impl Filler<'_> {
    fn fill(&mut self, kind: &str) -> Result<Filled, Stop> {
        let setup = self.setup;
        let per = setup.period.unwrap_or(Period::Day);
        let days = setup.days.unwrap_or(DAYS);
        let field = setup.field.as_deref().unwrap_or_default();
        Ok(match kind {
            "assigned-to-me-gadget" => self.table(
                "assignee = currentUser() AND resolution = Unresolved
                    ORDER BY priority DESC, updated DESC",
            )?,
            "in-progress-gadget" => self.table(
                "assignee = currentUser() AND resolution = Unresolved
                    AND statusCategory = 'In Progress' ORDER BY priority DESC, updated DESC",
            )?,
            "voted-gadget" => self.table_of("issuekey in votedIssues()")?,
            "watched-gadget" => self.table_of("issuekey in watchedIssues()")?,
            "filter-results-gadget" => {
                let results = self.source()?;
                self.as_table(results)
            }
            "favourite-filters-gadget" => self.filters(),
            "quicklinks-gadget" => Filled::Links(&SYSTEM_FILTERS),
            "project-gadget" => self.spaces()?,
            "introduction-dashboard-item" => match &setup.text {
                Some(Text::Html(html)) => Filled::Text {
                    document: from_html(html),
                    left_out: leaves_out(html),
                },
                Some(Text::Document(document)) => Filled::Text {
                    document: document.clone(),
                    left_out: false,
                },
                None => Filled::Nothing,
            },
            "activitystream-gadget" => self.activity()?,
            "labels-gadget" => {
                let keys = self.space_keys()?;
                let found = self.find(&format!("project in ({})", keys.join(", ")))?;
                let field = setup.field.as_deref().unwrap_or("labels");
                let mut slices = by_field(&found.ids, field, &self.lookup(&self.no_past()?));
                slices.retain(|slice| slice.value.is_some());
                Filled::Slices {
                    slices,
                    total: self.count(&found.ids),
                }
            }
            "road-map-gadget" => {
                self.content.only_copied_spaces = self.here.names.only_some_spaces();
                self.versions(days)?
            }
            "issuescalendar-gadget" => self.calendar()?,
            "stats-gadget" => {
                let resolved = setup.resolved.unwrap_or(false);
                let ids = self.source_with(resolved)?.ids;
                let mut slices = by_field(&ids, field, &self.lookup(&self.no_past()?));
                self.sort(&mut slices, field, setup.order.unwrap_or(ORDER));
                Filled::Slices {
                    slices,
                    total: self.count(&ids),
                }
            }
            "two-dimensional-stats-gadget" => {
                let ids = self.source()?.ids;
                let second = setup.second_field.as_deref().unwrap_or_default();
                Filled::Grid {
                    grid: by_two(&ids, field, second, &self.lookup(&self.no_past()?)),
                    rows: setup.number.unwrap_or(5).into(),
                    totals: setup.totals.unwrap_or(true),
                }
            }
            "pie-chart-gadget" | "heat-map-gadget" => {
                let ids = self.source()?.ids;
                Filled::Slices {
                    slices: by_field(&ids, field, &self.lookup(&self.no_past()?)),
                    total: self.count(&ids),
                }
            }
            "workloadpie-gadget" => {
                let ids = self.source()?.ids;
                let which = setup.which_time.unwrap_or(WhichTime::Left);
                let found = ids.iter().filter_map(|id| self.here.index.item(*id));
                let times: Vec<_> = found.map(|item| which.of(&Time::of(item))).collect();
                Filled::Loads {
                    loads: workload(&ids, &self.lookup(&self.no_past()?), field, true),
                    which,
                    whole: times.iter().flatten().sum(),
                    without: times.iter().filter(|it| it.is_none()).count(),
                }
            }
            "created-vs-resolved-issues-chart-gadget" => {
                let (ids, past) = self.with_past(&[Logged::Resolution])?;
                let add_up = setup.add_up.unwrap_or(true);
                let about = self.lookup(&past);
                let mut chart = over_time::created_resolved(&ids, &about, per, days, add_up);
                let marked = setup.versions.unwrap_or_default();
                chart.versions.retain(|(_, name)| marked.has(name));
                Filled::CreatedResolved {
                    chart,
                    trend: setup.trend.unwrap_or(false),
                }
            }
            "recently-created-chart-gadget" => {
                let ids = self.source()?.ids;
                let about = self.no_past()?;
                let about = self.lookup(&about);
                Filled::RecentlyCreated(over_time::recently_created(&ids, &about, per, days))
            }
            "resolution-time-gadget" => {
                let ids = self.source()?.ids;
                let about = self.no_past()?;
                let about = self.lookup(&about);
                Filled::Bars(over_time::resolution_time(&ids, &about, per, days))
            }
            "average-age-chart-gadget" => {
                let (ids, past) = self.with_past(&[Logged::Resolution])?;
                Filled::Ages(over_time::average_age(&ids, &self.lookup(&past), per, days))
            }
            "time-since-chart-gadget" => {
                let ids = self.source()?.ids;
                let date = setup.date_field.as_deref().unwrap_or("created");
                let add_up = setup.add_up.unwrap_or(false);
                let about = self.no_past()?;
                let about = self.lookup(&about);
                Filled::Bars(over_time::time_since(&ids, date, &about, per, days, add_up))
            }
            "timeinstatus-gadget" => self.in_status(InStatus::Time, per, days)?,
            "numberoftimesinstatus-gadget" => self.in_status(InStatus::Times, per, days)?,
            "firstresponse-gadget" => {
                let ids = self.source()?.ids;
                let responses = self.here.store.first_responses(&ids)?;
                let about = self.no_past()?;
                let about = self.lookup(&about);
                Filled::Bars(over_time::first_response(
                    &ids, &responses, &about, per, days,
                ))
            }
            "bubble-chart-dashboard-item" => self.bubbles()?,
            "greenhopper-gadget-sprint-days-remaining" => {
                let (_, sprint) = self.sprint()?;
                Filled::DaysLeft {
                    left: self.days_left(&sprint).ok_or(Problem::NoSprint)?,
                    sprint,
                }
            }
            "greenhopper-gadget-sprint-burndown" => {
                self.about_sprint(|sprint, _, (measure, by), report, _| Filled::Burndown {
                    sprint,
                    report: Box::new(report),
                    measure,
                    by,
                })?
            }
            "greenhopper-gadget-sprint-health" => {
                let with_people = setup.assignees.unwrap_or(true);
                self.about_sprint(|sprint, about, by, report, last| Filled::Health {
                    health: health(&sprint, about, by, &report, with_people, last),
                    sprint,
                })?
            }
            _ => Filled::Nothing,
        })
    }

    /// For what doesn't need any history.
    fn no_past(&self) -> Result<Past, StoreError> {
        Past::load(self.here.store, self.here.index, &[])
    }

    fn lookup<'b>(&'b self, past: &'b Past) -> Lookup<'b> {
        Lookup {
            past,
            index: self.here.index,
            names: self.here.names,
            days: self.here.days,
            now: self.here.now,
        }
    }

    /// Without the ones that aren't in the local copy.
    fn count(&self, ids: &[u64]) -> usize {
        ids.iter()
            .filter(|id| self.here.index.item(**id).is_some())
            .count()
    }

    fn find(&mut self, jql: &str) -> Result<Results, Problem> {
        let query = parse(jql).map_err(|error| Problem::Refused(error.message.into()))?;
        let results = look(&query, &self.here)?;
        self.content.jql = Some(write(&query));
        self.content.by = Some(results.by.clone());
        self.content.missing.not_copied = results.missing;
        self.content.complete = results.complete;
        self.content.only_copied_spaces = results.only_copied_spaces;
        Ok(results)
    }

    fn jql(&self) -> Result<Option<String>, Problem> {
        let source = self.setup.source.as_ref().ok_or(Problem::NotSetUp)?;
        jql_of(source, self.here.names)
    }

    fn source(&mut self) -> Result<Results, Stop> {
        self.source_with(true)
    }

    /// Finished work counts only when `resolved` is on.
    fn source_with(&mut self, resolved: bool) -> Result<Results, Stop> {
        if let Some(jql) = self.jql()? {
            let jql = match resolved {
                true => jql,
                false => unresolved(&jql)?,
            };
            return Ok(self.find(&jql)?);
        }
        let Some(Source::Board(id)) = &self.setup.source else {
            return Err(Problem::NotSetUp.into());
        };
        let settings = self.board(id)?;
        let mut ids = self.items_of(&settings)?;
        let index = self.here.index;
        // Before the others go, because nobody knows whether these are finished.
        let missing = ids.len() - self.count(&ids);
        ids.retain(|id| {
            let item = index.item(*id);
            resolved || item.is_none_or(|item| item.get("resolution").is_none())
        });
        self.content.missing.not_copied = missing;
        Ok(Results {
            ids,
            by: AnsweredBy::Jirst,
            missing,
            complete: true,
            failed: false,
            only_copied_spaces: false,
        })
    }

    /// The work items of the source with their history.
    fn with_past(&mut self, needs: &[Logged]) -> Result<(Vec<u64>, Arc<Past>), Stop> {
        let ids = self.source()?.ids;
        let here = self.here;
        let past = here.shared.past(here.store, here.index, &ids)?;
        self.content.missing.history = past.incomplete_among(&ids, needs);
        Ok((ids, past))
    }

    /// A report that is only about history shows nothing while there is none.
    fn needs_history(&self, of: usize) -> Result<(), Problem> {
        let missing = self.content.missing.history;
        match missing > 0 && missing >= of {
            true => Err(Problem::HistoryComing(missing)),
            false => Ok(()),
        }
    }

    fn table(&mut self, jql: &str) -> Result<Filled, Problem> {
        let results = self.find(jql)?;
        Ok(self.as_table(results))
    }

    /// Finished work is in it only when someone asked for that.
    fn table_of(&mut self, jql: &str) -> Result<Filled, Problem> {
        let jql = match self.setup.resolved {
            Some(true) => jql.into(),
            _ => unresolved(jql)?,
        };
        self.table(&format!("{jql} ORDER BY updated DESC"))
    }

    fn as_table(&self, results: Results) -> Filled {
        let columns = self.setup.columns.clone();
        Filled::Table {
            results,
            rows: self.setup.number.unwrap_or(ROWS).into(),
            columns: columns.unwrap_or_else(|| COLUMNS.map(String::from).into()),
        }
    }

    fn filters(&self) -> Filled {
        let all = self.here.names.things(RefKind::Filter);
        let starred = all.filter(|(_, json)| json["favourite"] == true);
        let each = starred.map(|(id, json)| {
            let jql = json["jql"].as_str().unwrap_or_default();
            let count = || {
                let query = parse(jql).map_err(|error| Problem::Refused(error.message.into()))?;
                let found = look(&query, &self.here)?;
                Ok(Count {
                    items: found.ids.len(),
                    complete: found.complete,
                    only_copied_spaces: found.only_copied_spaces,
                })
            };
            let name = self.here.names.thing(RefKind::Filter, id);
            StarredFilter {
                id: id.into(),
                name: name.map_or("", |(name, _)| name).into(),
                jql: jql.into(),
                count: self.setup.counts.unwrap_or(true).then(count),
            }
        });
        Filled::Filters(each.collect())
    }

    fn space_key(&self, id: &str) -> Result<String, Problem> {
        space_key(id, self.here.names)
    }

    fn space_keys(&self) -> Result<Vec<String>, Problem> {
        let all = self.setup.spaces.iter();
        all.map(|id| self.space_key(id)).collect()
    }

    /// The ones that someone chose, or all.
    fn chosen_spaces(&self) -> Result<Vec<&str>, Problem> {
        self.space_keys()?;
        if self.setup.spaces.is_empty() {
            let all = self.here.names.things(RefKind::Space);
            return Ok(all.map(|(id, _)| id).collect());
        }
        Ok(self.setup.spaces.iter().map(|id| &**id).collect())
    }

    fn spaces(&self) -> Result<Filled, Problem> {
        let names = self.here.names;
        let each = self.chosen_spaces()?.into_iter().filter_map(|id| {
            let (name, json) = names.thing(RefKind::Space, id)?;
            let key = json["key"].as_str()?;
            let number: Option<u64> = id.parse().ok();
            let mut boards = names.things(RefKind::Board);
            let board = boards.find(|(_, json)| {
                let space = json["location"]["projectId"].as_u64();
                space.is_some() && space == number
            });
            Some(SpaceRow {
                id: id.into(),
                key: key.into(),
                name: name.into(),
                lead: Person::of(&json["lead"]),
                board: board.map(|(id, _)| id.into()),
                has_versions: names.versions_of(id).next().is_some(),
            })
        });
        Ok(Filled::Spaces(each.collect()))
    }

    fn versions(&self, days: u16) -> Result<Filled, Problem> {
        let (names, index) = (self.here.names, self.here.index);
        let today = self.here.days.day(self.here.now);
        let soon = today..=today + chrono::Days::new(days.into());
        let mut all = Vec::new();
        for space in self.chosen_spaces()? {
            for (id, json) in names.versions_of(space) {
                let day = names.version_dates(id).1.filter(|day| soon.contains(day));
                let is_open = json["released"] != true && json["archived"] != true;
                all.extend(day.filter(|_| is_open).map(|day| VersionDue {
                    id: id.into(),
                    name: json["name"].as_str().unwrap_or_default().into(),
                    space: space.into(),
                    day,
                    resolved: 0,
                    all: 0,
                }));
            }
        }
        all.sort_by(|a, b| (a.day, &a.name).cmp(&(b.day, &b.name)));
        all.truncate(self.setup.number.unwrap_or(ROWS).into());
        for item in index.iter() {
            for version in all.iter_mut().filter(|it| item.has("fixVersions", &it.id)) {
                version.all += 1;
                version.resolved += usize::from(item.get("resolution").is_some());
            }
        }
        Ok(Filled::Versions(all))
    }

    fn calendar(&mut self) -> Result<Filled, Stop> {
        let ids = self.source()?.ids;
        let (names, index, days) = (self.here.names, self.here.index, self.here.days);
        let field = self.setup.date_field.as_deref().unwrap_or("duedate");
        let found = || ids.iter().filter_map(|id| index.item(*id));
        let day = |fact: &Fact| match fact {
            Fact::Date(day) => Some(*day),
            Fact::Time(at) => Some(days.day(*at)),
            _ => None,
        };
        let mut items: Vec<_> = found()
            .filter_map(|item| Some((day(item.get(field)?)?, item.id)))
            .collect();
        // Those of one day stay in the order of the query.
        items.sort_by_key(|(day, _)| *day);
        let mut versions = Vec::new();
        if self.setup.versions != Some(MarkedVersions::None) {
            let spaces = found().filter_map(|item| item.first("project"));
            let spaces: HashSet<&str> = spaces.map(|space| &*space.id).collect();
            for space in spaces {
                for (id, json) in names.versions_of(space) {
                    let day = names.version_dates(id).1;
                    versions.extend(day.map(|day| VersionOn {
                        day,
                        name: json["name"].as_str().unwrap_or_default().into(),
                        id: id.into(),
                        space: space.into(),
                    }));
                }
            }
            versions.sort();
        }
        Ok(Filled::Calendar { items, versions })
    }

    /// The ones without a value stay last.
    fn sort(&self, slices: &mut [Slice], field: &str, by: SortBy) {
        let kind = self.here.names.kind_of(field);
        let entries = kind.map_or(vec![], |kind| self.here.names.entries(kind));
        let places: HashMap<&str, usize> = entries
            .iter()
            .zip(0..)
            .map(|(it, at)| (it.id, at))
            .collect();
        let end = slices.len() - usize::from(slices.last().is_some_and(|it| it.value.is_none()));
        // Labels and people have no order of their own, so those go by name.
        slices[..end].sort_by_cached_key(|slice| {
            let value = slice.value.as_ref();
            let place = value.and_then(|it| places.get(&*it.ids[0]).copied());
            let count = if by.count { slice.count() } else { 0 };
            let name = value.map(|it| it.name.to_lowercase());
            (count, place.unwrap_or(usize::MAX), name)
        });
        if by.descending {
            slices[..end].reverse();
        }
    }

    fn in_status(&mut self, what: InStatus, per: Period, days: u16) -> Result<Filled, Stop> {
        let (ids, past) = self.with_past(&[Logged::Status, Logged::Resolution])?;
        self.needs_history(self.count(&ids))?;
        let mut statuses = self.setup.statuses.clone();
        let is_chosen = !statuses.is_empty();
        if !is_chosen {
            let all = self.here.names.things(RefKind::Status);
            statuses = all.map(|(id, _)| id.into()).collect();
        }
        let about = self.lookup(&past);
        let mut periods = over_time::in_status(&ids, &about, per, days, what, &statuses);
        if !is_chosen {
            // A site has hundreds of them, and this work was in a few.
            let used: Vec<bool> = (0..statuses.len())
                .map(|at| periods.iter().any(|(.., all)| all[at] > 0.))
                .collect();
            let mut each = used.iter();
            statuses.retain(|_| each.next() == Some(&true));
            for (.., all) in &mut periods {
                let mut each = used.iter();
                all.retain(|_| each.next() == Some(&true));
            }
        }
        Ok(Filled::InStatus {
            what,
            statuses,
            periods,
        })
    }

    fn bubbles(&mut self) -> Result<Filled, Stop> {
        let ids = self.source()?.ids;
        let index = self.here.index;
        let open = ids.iter().filter_map(|id| index.item(*id));
        let open: Vec<_> = open
            .filter(|item| item.get("resolution").is_none())
            .collect();
        let ids: Vec<u64> = open.iter().map(|item| item.id).collect();
        let mut talks = self.here.store.talks(&ids)?;
        let each = open.into_iter().filter_map(|item| {
            let Some(Fact::Time(created)) = item.get("created") else {
                return None;
            };
            let (comments, people, votes) = talks.remove(&item.id).unwrap_or_default();
            Some(Bubble {
                item: item.id,
                days: (self.here.now - *created).num_seconds().max(0) as f64 / 86_400.,
                comments,
                people,
                votes,
            })
        });
        Ok(Filled::Bubbles {
            all: each.collect(),
            size: self.setup.bubble_size.unwrap_or(BubbleSize::People),
            scale: self.setup.scale.unwrap_or(Scale::Straight),
        })
    }

    fn activity(&mut self) -> Result<Filled, Stop> {
        let (store, index) = (self.here.store, self.here.index);
        let mut items: Vec<_> = match &self.setup.source {
            None => {
                self.content.only_copied_spaces = self.here.names.only_some_spaces();
                index.iter().collect()
            }
            Some(_) => {
                let ids = self.source()?.ids;
                ids.iter().filter_map(|id| index.item(*id)).collect()
            }
        };
        let updated = |item: &crate::facts::Facts| match item.get("updated") {
            Some(Fact::Time(at)) => *at,
            _ => DateTime::<Utc>::MIN_UTC,
        };
        items.sort_by_key(|item| (std::cmp::Reverse(updated(item)), item.id));
        let wanted = usize::from(self.setup.number.unwrap_or(ROWS));
        let people = &self.setup.people;
        let mut all: Vec<Activity> = Vec::new();
        let mut missing = 0;
        for some in items.chunks(AT_ONCE) {
            // Nothing happens to a work item after its last update.
            if all.len() == wanted
                && let Some(oldest) = all.last()
                && updated(some[0]) < oldest.at
            {
                break;
            }
            let ids: Vec<u64> = some.iter().map(|item| item.id).collect();
            let past = Past::load(store, index, &ids)?;
            missing += past.incomplete_among(&ids, &[Logged::Status]);
            for (item, entries) in store.history_of(&ids)? {
                // The other end of what happened to the child itself.
                let entries = entries.into_iter().filter(|it| it.field != Logged::Child);
                let entries: Vec<Entry> = entries.collect();
                // Everything that one person changed in one go is one change in Jira too.
                all.extend(entries.chunk_by(|a, b| a.id == b.id).map(|some| Activity {
                    item,
                    who: some[0].by.clone(),
                    at: some[0].at,
                    did: Did::Changed(some.to_vec()),
                }));
            }
            all.extend(store.written(&ids)?);
            all.retain(|it| {
                let who = it.who.as_ref();
                people.is_empty() || who.is_some_and(|who| people.contains(&who.id))
            });
            all.sort_by_key(|it| (std::cmp::Reverse(it.at), it.item));
            all.truncate(wanted);
        }
        self.content.missing.history = missing;
        if all.is_empty() {
            self.needs_history(items.len())?;
        }
        Ok(Filled::Activity(all))
    }

    fn board(&self, id: &str) -> Result<BoardSettings, Stop> {
        if let Some(settings) = self.here.store.board_settings(id)? {
            return Ok(settings);
        }
        Err(match self.here.names.thing(RefKind::Board, id) {
            Some(_) => Problem::BoardComing,
            None => Problem::Gone(RefKind::Board),
        }
        .into())
    }

    fn items_of(&self, settings: &BoardSettings) -> Result<Vec<u64>, Stop> {
        let here = self.here;
        let answers = here.store.board_answers(&settings.id)?;
        let found = items_of(settings, here.index, here.names, &answers, here.now);
        found.map_err(|_| {
            // Sync asks Jira about the queries of a board.
            let refused = match answers.get("") {
                Some(Answer::Refused { message }) => Problem::Refused(message.clone()),
                _ => Problem::BoardComing,
            };
            refused.into()
        })
    }

    /// The board that the gadget is about, and its sprint.
    fn sprint(&self) -> Result<(BoardSettings, Sprint), Stop> {
        let settings = self.board(self.setup.board.as_deref().unwrap_or_default())?;
        let sprint = match self.setup.sprint {
            Some(id) => {
                let closed = self.here.store.closed_sprints(&settings.id)?;
                let known = self.here.names.sprints().into_iter().map(|(it, _)| it);
                let all = settings.sprints.iter().cloned().chain(closed).chain(known);
                let found = all.into_iter().find(|it| it.id == id);
                found.ok_or(Problem::Gone(RefKind::Sprint))?
            }
            None => {
                let all: Vec<&Sprint> = settings.active_sprints().collect();
                match all[..] {
                    [] => return Err(Problem::NoSprint.into()),
                    [one] => one.clone(),
                    _ => {
                        let all = all.iter().map(|it| (it.id, it.name.clone()));
                        return Err(Problem::WhichSprint(all.collect()).into());
                    }
                }
            }
        };
        // A future one has nothing to tell.
        match sprint.start.is_some_and(|start| start <= self.here.now) {
            true => Ok((settings, sprint)),
            false => Err(Problem::NoSprint.into()),
        }
    }

    fn days_left(&self, sprint: &Sprint) -> Option<Left> {
        let days = self.here.days;
        let today = days.day(self.here.now);
        let end = days.day(sprint.completed.or(sprint.end)?);
        if sprint.completed.is_some() || end < today {
            return Some(Left::Ended((today - end).num_days().max(0) as usize));
        }
        let left = today.iter_days().take_while(|day| *day <= end);
        let work = left.filter(|day| !days.off.contains(&chrono::Datelike::weekday(day)));
        Some(Left::Days(work.count()))
    }

    fn about_sprint(
        &mut self,
        show: impl FnOnce(Sprint, &About, (Measure, String), SprintReport, DateTime<Utc>) -> Filled,
    ) -> Result<Filled, Stop> {
        let (settings, one) = self.sprint()?;
        let here = self.here;
        let items = self.items_of(&settings)?;
        let past = here.shared.past(here.store, here.index, &items)?;
        let about = About {
            settings: &settings,
            items: &items,
            past: &past,
            index: here.index,
            names: here.names,
            days: here.days,
            now: here.now,
        };
        // What the board itself counts comes first.
        let by = measures(&settings, here.index, here.names)
            .into_iter()
            .next()
            .unwrap_or((Measure::Items, String::new()));
        let report = sprint(&about, &one, &by.0);
        self.content.missing = report.missing;
        self.needs_history(self.count(&items))?;
        let last = one.completed.unwrap_or(here.now);
        Ok(show(one, &about, by, report, last))
    }
}

fn look(query: &Query, here: &Here) -> Result<Results, Problem> {
    if is_history(query) {
        // ponytail: always the last first. Another order only counts in "All work".
        let viewed = here.store.viewed().map_err(|_| Problem::Unreadable)?;
        let viewed = viewed.into_iter();
        let ids = viewed.filter_map(|(it, _)| match it {
            Viewed::Item(id) => Some(id),
            _ => None,
        });
        return Ok(Results {
            ids: ids.collect(),
            by: AnsweredBy::Jirst,
            missing: 0,
            complete: true,
            failed: false,
            only_copied_spaces: false,
        });
    }
    run(query, here.names, here.index, here.now).or_else(|_| {
        let jql = for_jira(query);
        if let Some(message) = here.refused.get(&jql) {
            return Err(Problem::Refused(message.clone()));
        }
        // An answer that can't be read is asked for again.
        let answer = here.store.answer(&jql).ok().flatten();
        answer.ok_or(Problem::NeedsJira { jql })
    })
}

/// The query of a source. `None` for a board, which has more than one.
pub fn jql_of(source: &Source, names: &Names) -> Result<Option<String>, Problem> {
    Ok(Some(match source {
        Source::Filter(id) => {
            let filter = names.thing(RefKind::Filter, id);
            let jql = filter.and_then(|(_, json)| json["jql"].as_str());
            jql.ok_or(Problem::FilterNotShared)?.into()
        }
        Source::Space(id) => format!("project = {}", space_key(id, names)?),
        Source::Jql(jql) => jql.clone(),
        Source::Board(_) => return Ok(None),
    }))
}

fn space_key(id: &str, names: &Names) -> Result<String, Problem> {
    let space = names.thing(RefKind::Space, id);
    let key = space.and_then(|(_, json)| json["key"].as_str());
    Ok(quote(key.ok_or(Problem::Gone(RefKind::Space))?))
}

/// The same query without finished work.
fn unresolved(jql: &str) -> Result<String, Problem> {
    both(jql, "resolution = Unresolved").map_err(|error| Problem::Refused(error.message.into()))
}

/// Whether the reader of html skips something that shows in a browser.
// ponytail: looks for the text of the tags, so an example of html in the text counts too. That
// only gives a link to Jira that nobody needs.
fn leaves_out(html: &str) -> bool {
    let html = html.to_ascii_lowercase();
    let tags = [
        "<script", "<iframe", "<img", "<svg", "<object", "<embed", "<video", "<audio", "<form",
        "<input", "<style", "<canvas",
    ];
    tags.iter().any(|tag| html.contains(tag))
}

fn health(
    sprint: &Sprint,
    about: &About,
    (measure, by): (Measure, String),
    report: &SprintReport,
    with_people: bool,
    last: DateTime<Utc>,
) -> Health {
    let (first, now) = (report.steps.first(), report.steps.last());
    let change = first.zip(now).map(|(first, now)| now.scope - first.scope);
    let open: Vec<u64> = report.open.iter().map(|row| row.id).collect();
    let mut attention = attention(about, &open);
    // What waits for work that we can't see is waiting too.
    let blocked = |it: &crate::reports::insights::Attention| {
        !it.blocked_by.is_empty() || !it.blocked_by_unknown.is_empty()
    };
    attention.sort_by_key(|it| it.item);
    let mut assignees: Vec<Named> = Vec::new();
    if with_people {
        let rows = report.open.iter().chain(&report.done);
        let items = rows.filter_map(|row| about.index.item(row.id));
        for person in items.filter_map(|item| item.first("assignee")) {
            if !assignees.iter().any(|it| it.id == person.id) {
                assignees.push(person.clone());
            }
        }
        assignees.sort_by_cached_key(|it| it.name.to_lowercase());
    }
    let time_gone = sprint.start.zip(sprint.end).and_then(|(start, end)| {
        let work = |over: std::ops::Range<DateTime<Utc>>| {
            let off = about.days.off_in(&over).into_iter();
            let off: f64 = off.map(|it| (it.end - it.start).as_seconds_f64()).sum();
            (over.end - over.start).as_seconds_f64() - off
        };
        let whole = work(start..end.max(start));
        (whole > 0.).then(|| (work(start..last.clamp(start, end.max(start))) / whole).min(1.))
    });
    Health {
        time_gone,
        done: now.map_or(0., |step| step.done),
        scope: now.map_or(0., |step| step.scope),
        measure,
        by,
        scope_change: change
            .filter(|_| report.committed > 0.)
            .map(|it| it / report.committed),
        flagged: attention
            .iter()
            .filter(|it| it.flagged)
            .map(|it| it.item)
            .collect(),
        blocked: attention
            .iter()
            .filter(|it| blocked(it))
            .map(|it| it.item)
            .collect(),
        assignees,
    }
}

#[derive(Deserialize)]
struct Comment {
    created: Option<String>,
    author: Option<Value>,
    body: Option<Value>,
}

/// Per work item how many comments it has, how many people wrote them, and its votes.
type Talks = HashMap<u64, (usize, usize, usize)>;

impl Store {
    fn talks(&self, items: &[u64]) -> Result<Talks, StoreError> {
        // The text of 10,000 work items is a lot to decrypt for one thread.
        let parts = items.chunks(items.len().div_ceil(4).max(500));
        thread::scope(|scope| {
            let parts = parts.map(|part| {
                let store = self.again();
                scope.spawn(move || store?.talks_of(part))
            });
            let parts: Vec<_> = parts.collect();
            let mut all = Talks::new();
            for part in parts {
                all.extend(part.join().unwrap_or_else(|it| resume_unwind(it))?);
            }
            Ok(all)
        })
    }

    fn talks_of(&self, items: &[u64]) -> Result<Talks, StoreError> {
        let sql = "SELECT id, json_array_length(fields, '$.comment.comments'),
                -- Most have none, and this reads all of its text once more.
                CASE WHEN json_array_length(fields, '$.comment.comments') > 0 THEN
                    (SELECT count(DISTINCT json_extract(value, '$.author.accountId'))
                        FROM json_each(fields, '$.comment.comments')) END,
                json_extract(fields, '$.votes.votes')
            FROM work_item WHERE id IN (SELECT value FROM json_each(?1))";
        let mut query = self.db.prepare_cached(sql)?;
        let count = |row: &rusqlite::Row, at| {
            let count: Option<i64> = row.get(at)?;
            Ok::<_, rusqlite::Error>(count.unwrap_or_default() as usize)
        };
        let rows = query.query_map([serde_json::json!(items).to_string()], |row| {
            let talk = (count(row, 1)?, count(row, 2)?, count(row, 3)?);
            Ok((row.get::<_, i64>(0)? as u64, talk))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What people wrote on these work items, and who made them.
    fn written(&self, items: &[u64]) -> Result<Vec<Activity>, StoreError> {
        let sql = "SELECT id, json_extract(fields, '$.created'),
                json_extract(fields, '$.creator'), json_extract(fields, '$.comment.comments')
            FROM work_item WHERE id IN (SELECT value FROM json_each(?1))";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([serde_json::json!(items).to_string()])?;
        let person = |json: Option<Value>| Person::of(&json?).map(Arc::new);
        let read = |json: &str| serde_json::from_str(json).map_err(|_| StoreError::Damaged);
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let item = row.get::<_, i64>(0)? as u64;
            let created: Option<String> = row.get(1)?;
            let creator: Option<String> = row.get(2)?;
            let comments: Option<String> = row.get(3)?;
            let at = created.as_deref().and_then(crate::facts::time);
            if let Some(at) = at {
                all.push(Activity {
                    item,
                    who: person(creator.as_deref().map(read).transpose()?),
                    at,
                    did: Did::Created,
                });
            }
            let comments = comments.as_deref().unwrap_or("[]");
            let comments: Vec<Comment> =
                serde_json::from_str(comments).map_err(|_| StoreError::Damaged)?;
            for comment in comments {
                let at = comment.created.as_deref().and_then(crate::facts::time);
                let text = comment.body.as_ref().map(adf::plain).unwrap_or_default();
                all.extend(at.map(|at| Activity {
                    item,
                    who: person(comment.author),
                    at,
                    did: Did::Commented(text.chars().take(START).collect()),
                }));
            }
        }
        Ok(all)
    }
}
