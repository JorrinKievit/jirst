//! Plans: work of several boards, spaces and filters over time, and changes to it that Jira doesn't
//! get before someone saves them.

mod capacity;
mod estimates;
mod file;
mod import;
mod overview;
mod program;
mod releases;
mod schedule;
mod scope;
#[cfg(test)]
mod tests;
mod tiles;
mod view;
mod warnings;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    board::{CardColour, Sprint},
    edits::{
        Change, EditError, NewItem, Step, add_steps, differences, is_new, new_id,
        scenario::{seen_now, to_save, values_of, with_steps},
    },
    facts::{Fact, Facts, Index},
    jql::Names,
    model::{RefKind, WorkItem},
    spans::{DateRules, From, Span, spans, sprint_days, start_field},
    store::{Store, StoreError, read_setting, set_setting},
    timeline::{Dependencies, TimelineView, dependencies, linked},
};

pub use capacity::{
    AHEAD, BACK, Load, Period, PeriodState, PlanTeam, Style, loads, periods, spread, sprint_load,
};
pub use estimates::{Estimate, Estimated, PointsIn};
pub use file::{from_file, read_file, to_file};
pub use overview::{AROUND_TODAY, Blocker, Holds, Overview, TeamWork, Top, overview};
pub use program::{Placed, ProgramBoard, Room, add_sprints, placed, put, rooms};
pub use releases::{PlanVersion, spaces, versions};
pub use schedule::{Allowed, Overwrite, Schedule, Why, schedule};
pub use scope::{Outside, why_not};
pub use tiles::{GroupBy, Lifted, Tile, tiles};
pub use view::{
    ByDependency, DateTo, NewDates, PlanFilter, Progress, TEAM, lanes, narrow, progress, set_dates,
    whole,
};
pub use warnings::Warning;

/// The most work items in a plan, as in Jira.
const MOST_ITEMS: usize = 10_000;
/// What the setting with a plan starts with. Its id follows.
const PLAN: &str = "app.plan.";
/// The same for how someone looks at it.
const PLAN_VIEW: &str = "app.plan_view.";
/// A higher number is from a newer Jirst.
const VERSION: u64 = 1;
/// The same for the views that someone saved of it.
const PLAN_VIEWS: &str = "app.views.plan.";
/// How long a plan stays in the trash, as in Jira.
const TRASH_KEEPS: TimeDelta = TimeDelta::days(60);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// Random.
    pub id: String,
    pub name: String,
    pub sources: Vec<Source>,
    pub leave_out: LeaveOut,
    pub dates: PlanDates,
    pub estimate: Estimate,
    /// Blocked work may be in the same sprint as what blocks it.
    pub same_period: bool,
    pub teams: Vec<PlanTeam>,
    pub releases: Vec<CrossRelease>,
    /// Never empty.
    pub scenarios: Vec<Scenario>,
    /// The place of the one that shows.
    pub open: usize,
    pub boards: Vec<ProgramBoard>,
    pub state: PlanState,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan {
            id: random_id(),
            name: String::new(),
            sources: Vec::new(),
            leave_out: LeaveOut::default(),
            dates: PlanDates::default(),
            estimate: Estimate::Points,
            same_period: false,
            teams: Vec::new(),
            releases: Vec::new(),
            scenarios: vec![Scenario::default()],
            open: 0,
            boards: Vec::new(),
            state: PlanState::Active,
        }
    }
}

/// Without names, so Jira content can't end up in a log.
impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Plan({})", self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanState {
    Active,
    /// Since when.
    Archived(DateTime<Utc>),
    /// Since when. [`Store::empty_trash`] deletes it after 60 days.
    Trash(DateTime<Utc>),
}

/// The id of something in Jira that finds work items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Board(String),
    Space(String),
    Filter(String),
}

impl Source {
    fn reference(&self) -> (RefKind, &str) {
        match self {
            Source::Board(id) => (RefKind::Board, id),
            Source::Space(id) => (RefKind::Space, id),
            Source::Filter(id) => (RefKind::Filter, id),
        }
    }
}

/// Work that a source finds and that isn't in the plan. All by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LeaveOut {
    pub work_types: Vec<String>,
    pub statuses: Vec<String>,
    /// Work of which every version is in here. Archived ones don't have to be.
    pub versions: Vec<String>,
    /// Taken out by hand.
    pub items: Vec<u64>,
    /// How many days finished work stays. `None` is always.
    pub done_after: Option<u16>,
}

impl Default for LeaveOut {
    fn default() -> LeaveOut {
        LeaveOut {
            work_types: Vec::new(),
            statuses: Vec::new(),
            versions: Vec::new(),
            items: Vec::new(),
            done_after: Some(30),
        }
    }
}

/// Where dates come from, in this order: the two fields, the sprint, the version, the children.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanDates {
    /// The id of a field. Empty is "Start date", whatever id this site gives it.
    pub start: String,
    pub end: String,
    pub sprints: bool,
    pub versions: bool,
    pub children: bool,
}

impl Default for PlanDates {
    fn default() -> PlanDates {
        PlanDates {
            start: String::new(),
            end: "duedate".into(),
            sprints: false,
            versions: false,
            children: true,
        }
    }
}

impl PlanDates {
    /// The same for every level.
    pub fn rules(&self, names: &Names) -> DateRules {
        let start = match self.start.is_empty() {
            true => start_field(&names.fields()).unwrap_or_default(),
            false => self.start.clone(),
        };
        let all = [
            (true, From::Own),
            (self.sprints, From::Sprint),
            (self.versions, From::Version),
            (self.children, From::Children),
        ];
        let on = all.into_iter().filter(|(is_on, _)| *is_on);
        let from: Vec<From> = on.map(|(_, from)| from).collect();
        DateRules {
            start,
            end: self.end.clone(),
            parents: from.clone(),
            others: from,
        }
    }
}

/// Versions of several spaces that come out together. Only Jirst knows that.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossRelease {
    pub name: String,
    pub versions: Vec<String>,
}

/// Changes to the work of a plan that Jira doesn't have.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scenario {
    pub name: String,
    pub colour: CardColour,
    /// Change these with [`Scenario::add`] and [`Scenario::remove`].
    pub steps: Vec<Step>,
    /// Work that goes to a team of the plan only, with the id of that team.
    pub teams: BTreeMap<u64, String>,
    /// New work items that another scenario saved, until Jira has them.
    pub had: Vec<u64>,
}

impl Default for Scenario {
    fn default() -> Scenario {
        Scenario {
            name: String::new(),
            colour: CardColour::Blue,
            steps: Vec::new(),
            teams: BTreeMap::new(),
            had: Vec::new(),
        }
    }
}

/// What a drag, the schedule and the program board give.
#[derive(Clone, Default, PartialEq)]
pub struct PlanChange {
    pub steps: Vec<Step>,
    /// Work that goes to a team of the plan only, or away from one. That isn't a step.
    pub teams: Vec<(u64, Option<String>)>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("A plan can't hold this change")]
    NotInAPlan,
    #[error("A work item can't be below itself")]
    Circle,
    #[error("This plan has {items} work items, and 10,000 is the most")]
    TooMany { items: usize },
    /// The address of that site.
    #[error("This plan belongs to {0}")]
    OtherSite(String),
    #[error("This plan was made by a newer Jirst. Update Jirst to open it.")]
    Newer,
    #[error("This plan can't be read")]
    Damaged,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A plan from a file or from Jira, and the names of what didn't come along.
pub struct Taken {
    pub plan: Plan,
    pub left_out: Vec<String>,
}

fn random_id() -> String {
    format!("{:016x}", new_id())
}

impl Plan {
    /// The one that shows.
    pub fn scenario(&self) -> &Scenario {
        let last = self.scenarios.len().saturating_sub(1);
        &self.scenarios[self.open.min(last)]
    }

    /// Puts right what every plan has to have. `None` for something that a plan can't hold.
    fn checked(mut self) -> Option<Plan> {
        if self.scenarios.is_empty() {
            self.scenarios.push(Scenario::default());
        }
        self.open = self.open.min(self.scenarios.len() - 1);
        for scenario in &mut self.scenarios {
            // Jira has the others by now.
            scope::only_new(&mut scenario.had);
            let mut steps = scenario.steps.iter().enumerate();
            let is_fine = |(at, step): (usize, &Step)| {
                step.change.fits_a_plan() && step.after.iter().all(|it| *it < at)
            };
            if !steps.all(is_fine) {
                return None;
            }
        }
        Some(self)
    }
}

/// Gives a plan an id of its own, and a new one to every new work item in it, everywhere in the
/// plan. For a duplicate, so that saving both doesn't make one work item of two. Gives the
/// old and new ids.
pub fn fresh(plan: &mut Plan) -> Vec<(u64, u64)> {
    plan.id = random_id();
    let creates: HashSet<u64> = plan.scenarios.iter().flat_map(Scenario::creates).collect();
    renew(plan, creates)
}

/// Gives these new work items other ids, everywhere in the plan. Gives the old and new ones.
fn renew(plan: &mut Plan, all: impl IntoIterator<Item = u64>) -> Vec<(u64, u64)> {
    let ids: Vec<_> = all.into_iter().map(|id| (id, new_id())).collect();
    // Nothing else looks like these numbers, so this finds them wherever they are in a text.
    let Ok(mut text) = serde_json::to_string(plan) else {
        return Vec::new();
    };
    for (was, id) in &ids {
        text = text.replace(&was.to_string(), &id.to_string());
    }
    if let Ok(new) = serde_json::from_str(&text) {
        *plan = new;
    }
    ids
}

impl Scenario {
    /// The new work items that it makes.
    fn creates(&self) -> impl Iterator<Item = u64> {
        let creates = self.steps.iter().filter(|it| is_create(it));
        creates.map(|step| step.item)
    }

    /// Adds a change. A second one of the same thing goes into the first, and going back to the
    /// first value takes it away. `after` has places in [`Scenario::steps`].
    pub fn add(&mut self, mut step: Step) -> Result<(), PlanError> {
        if !step.change.fits_a_plan() {
            return Err(PlanError::NotInAPlan);
        }
        if is_create(&step) && (!is_new(step.item) || self.creates().any(|id| id == step.item)) {
            return Err(PlanError::Damaged);
        }
        step.after.retain(|at| *at < self.steps.len());
        let step = step.usual();
        let old = self.steps.iter().rposition(|old| old.is_about(&step));
        // With an earlier change it can be the way back to the first value.
        if old.is_none() && step.does_nothing() {
            return Ok(());
        }
        if let Some(parent) = step.change.parent()
            && is_circle(step.item, &parents(&self.steps), Some((step.item, parent)))
        {
            return Err(PlanError::Circle);
        }
        let is_rank = matches!(step.change, Change::Rank { .. });
        // The place of another one can go by the older place of this one.
        let is_used = |at: usize| {
            let mut later = self.steps[at + 1..].iter();
            is_rank && later.any(|it| is_rank_step(it) && it.change.names().contains(&step.item))
        };
        let Some(at) = old.filter(|at| !is_used(*at)) else {
            self.steps.push(step);
            return Ok(());
        };
        let mut merged = match is_rank {
            true => Some(step.clone()),
            false => self.steps[at].clone().then(step.change),
        };
        if let Some(merged) = &mut merged {
            merged.after.extend(&step.after);
            merged.after.sort_unstable();
            merged.after.dedup();
        }
        // It has to come after what it waits for, and after a new work item that it names.
        let named: Vec<u64> = merged.iter().flat_map(|it| it.change.names()).collect();
        let mut later = self.steps[at + 1..].iter();
        let moves = is_rank
            || step.after.iter().any(|it| *it >= at)
            || later.any(|it| is_create(it) && named.contains(&it.item));
        let mut last = merged.take_if(|_| moves);
        self.rebuild(|place, step| match place == at {
            true => merged.take().into_iter().collect(),
            false => vec![step],
        });
        if let Some(last) = &mut last {
            last.after.retain(|it| *it != at);
            last.after
                .iter_mut()
                .for_each(|it| *it -= usize::from(*it > at));
        }
        self.steps.extend(last);
        Ok(())
    }

    /// Takes changes away. With a new work item goes everything that needs it.
    pub fn remove(&mut self, steps: &[usize]) {
        let gone = self.goes_with(steps);
        let creates = gone.iter().map(|at| &self.steps[*at]);
        let creates = creates.filter(|step| is_create(step));
        let without: HashSet<u64> = creates.map(|step| step.item).collect();
        self.teams.retain(|id, _| !without.contains(id));
        for step in &mut self.steps {
            forget_parent(&mut step.change, &without);
        }
        self.rebuild(|at, step| match gone.contains(&at) {
            true => Vec::new(),
            false => vec![step],
        });
    }

    /// Everything that goes when these are taken away, with these.
    pub fn goes_with(&self, steps: &[usize]) -> BTreeSet<usize> {
        let steps = steps.iter().filter(|at| **at < self.steps.len());
        let mut gone: BTreeSet<usize> = steps.copied().collect();
        loop {
            let creates = self.steps.iter().enumerate();
            let creates = creates.filter(|(at, step)| gone.contains(at) && is_create(step));
            let without: HashSet<u64> = creates.map(|(_, step)| step.item).collect();
            let parents = parents(&self.steps);
            let needs = |step: &Step| {
                let is_out = |id: &u64| without.contains(id);
                match &step.change {
                    // Not when it goes elsewhere later, or came from elsewhere.
                    Change::Create(new) => {
                        new.above().is_some_and(|id| is_out(&id))
                            && parents[&step.item].is_some_and(|id| is_out(&id))
                    }
                    change => is_out(&step.item) || change.names().iter().any(is_out),
                }
            };
            let more = self.steps.iter().enumerate();
            let more = more.filter(|(at, step)| !gone.contains(at) && needs(step));
            let more: Vec<usize> = more.map(|(at, _)| at).collect();
            if more.is_empty() {
                return gone;
            }
            gone.extend(more);
        }
    }

    /// Puts other steps in the place of each. Nothing waits any more for one that goes.
    fn rebuild(&mut self, mut each: impl FnMut(usize, Step) -> Vec<Step>) {
        let mut places: Vec<Option<usize>> = Vec::with_capacity(self.steps.len());
        let mut steps = Vec::with_capacity(self.steps.len());
        for (at, mut step) in std::mem::take(&mut self.steps).into_iter().enumerate() {
            let after = step.after.iter().filter_map(|it| *places.get(*it)?);
            step.after = after.collect();
            let new = each(at, step);
            places.push((!new.is_empty()).then(|| steps.len() + new.len() - 1));
            steps.extend(new);
        }
        self.steps = steps;
    }

    /// The place of each new work item.
    fn places(&self) -> HashMap<u64, usize> {
        let creates = self.steps.iter().enumerate().filter(|it| is_create(it.1));
        creates.map(|(at, step)| (step.item, at)).collect()
    }

    /// The steps that have to go along with these, and these. `creates` is from
    /// [`Scenario::places`].
    fn with_needs(&self, steps: &[usize], creates: &HashMap<u64, usize>) -> Vec<usize> {
        let mut all: HashSet<usize> = HashSet::new();
        let mut next: Vec<usize> = steps.to_vec();
        while let Some(at) = next.pop() {
            let Some(step) = self.steps.get(at).filter(|_| !all.contains(&at)) else {
                continue;
            };
            all.insert(at);
            let named = step.change.names().into_iter().chain([step.item]);
            next.extend(named.filter_map(|id| creates.get(&id)));
            next.extend(&step.after);
        }
        let mut all: Vec<usize> = all.into_iter().collect();
        all.sort_unstable();
        all
    }
}

fn is_create(step: &Step) -> bool {
    matches!(step.change, Change::Create(_))
}

fn is_rank_step(step: &Step) -> bool {
    matches!(step.change, Change::Rank { .. })
}

/// Takes work items out of the parent that a new one is made with, and that a change starts from.
fn forget_parent(change: &mut Change, gone: &HashSet<u64>) {
    match change {
        Change::Create(new) if new.above().is_some_and(|id| gone.contains(&id)) => {
            new.leave_parent();
        }
        Change::Field { field, from, .. } if field == "parent" => {
            let id = from["id"].as_str().and_then(|id| id.parse().ok());
            if id.is_some_and(|id: u64| gone.contains(&id)) {
                *from = Value::Null;
            }
        }
        _ => {}
    }
}

/// The parents that these steps give.
fn parents(steps: &[Step]) -> HashMap<u64, Option<u64>> {
    let parent = |step: &Step| Some((step.item, step.change.parent()?));
    steps.iter().filter_map(parent).collect()
}

/// Whether a work item is above itself, with one more parent.
fn is_circle(
    item: u64,
    parents: &HashMap<u64, Option<u64>>,
    more: Option<(u64, Option<u64>)>,
) -> bool {
    let parent = |id: u64| match more {
        Some((child, parent)) if child == id => parent,
        _ => parents.get(&id).copied().flatten(),
    };
    let (mut at, mut seen) = (parent(item), HashSet::new());
    while let Some(id) = at.filter(|id| seen.insert(*id)) {
        if id == item {
            return true;
        }
        at = parent(id);
    }
    false
}

/// A plan with its open scenario, ready to draw.
pub struct Opened {
    /// Each one once, by rank.
    pub items: Vec<u64>,
    /// Of the whole site, with the changes of the scenario.
    pub index: Arc<Index>,
    /// Also of the other ends of dependencies.
    pub spans: HashMap<u64, Span>,
    pub dependencies: Dependencies,
    pub estimates: HashMap<u64, Estimated>,
    /// The board and field for the points of each work item. One that isn't in it can't have any,
    /// because no board of its space counts them.
    pub points: HashMap<u64, Arc<PointsIn>>,
    pub warnings: Vec<(u64, Warning)>,
    /// Jira has to answer these first.
    pub waits: Vec<Source>,
    pub gone: Vec<Source>,
    /// The ones in `items` that are only there for something below them.
    pub outside: HashMap<u64, Outside>,
    changed: HashMap<u64, WorkItem>,
    /// What counts for capacity, in the order of `items`.
    work: Vec<capacity::Work>,
    /// The first and last day of every sprint that has both.
    sprint_days: HashMap<u64, (NaiveDate, NaiveDate)>,
    /// The place of the team whose source finds the work item.
    found_for: HashMap<u64, usize>,
    /// The work that the scenario gives to a team of the plan only.
    own_teams: BTreeMap<u64, String>,
    /// The day it was opened.
    today: NaiveDate,
}

impl Opened {
    /// A work item that the scenario changes.
    pub fn changed(&self, id: u64) -> Option<&WorkItem> {
        self.changed.get(&id)
    }

    /// A work item with the changes of the scenario. `None` when it's gone.
    pub fn item(&self, store: &Store, id: u64) -> Result<Option<WorkItem>, StoreError> {
        if let Some(item) = self.changed.get(&id) {
            return Ok(Some(item.clone()));
        }
        match store.key_of(id)? {
            Some(key) => store.work_item(&key),
            None => Ok(None),
        }
    }
}

/// Puts the open scenario of a plan over the work items. The index of the rest of the app stays as
/// it is.
pub fn open(
    plan: &Plan,
    store: &Store,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
    zone: Tz,
) -> Result<Opened, PlanError> {
    let found = scope::found(plan, store, index, names, now)?;
    let scenario = plan.scenario();
    let has_new = scenario.steps.iter().any(is_create);
    let rank_field = names.field_of_type("gh-lexo-rank").filter(|_| has_new);
    let last = rank_field.map(|field| {
        let ranks = index.iter().filter_map(|item| match item.get(field)? {
            Fact::Text(rank) => Some(rank),
            _ => None,
        });
        (field, ranks.max().map(|rank| rank.to_string()))
    });
    let changed = with_steps(store, &scenario.steps, last, now)?;
    let before = index;
    let index = before.with(changed.values().map(Facts::of));
    let (mut items, outside) = scope::items(plan, &found, before, &index, names, now)?;
    // The index has no order, and tiles and lists would change places with every edit.
    let rank_field = names.field_of_type("gh-lexo-rank").unwrap_or_default();
    items.sort_by_cached_key(|id| {
        let rank = match index.item(*id).and_then(|it| it.get(rank_field)) {
            Some(Fact::Text(rank)) => Some(rank.clone()),
            _ => None,
        };
        (rank.is_none(), rank, *id)
    });

    let rules = plan.dates.rules(names);
    let mut all_spans = spans(&items, &rules, &index, names, zone);
    let kinds = TimelineView::default().kinds(names);
    let others = linked(&items, &kinds, &index);
    // Apart from the plan, or they would change the dates of a parent in it.
    let mut below = others.clone();
    let mut seen: HashSet<u64> = below.iter().copied().collect();
    let mut at = 0;
    while let Some(id) = below.get(at).copied() {
        let children = index.children(id).iter();
        below.extend(children.filter(|id| seen.insert(**id)));
        at += 1;
    }
    let mut theirs = spans(&below, &rules, &index, names, zone);
    all_spans.extend(others.iter().filter_map(|id| theirs.remove_entry(id)));
    let dependencies = dependencies(&items, &kinds, &all_spans, plan.same_period, &index, names);

    let points = match plan.estimate {
        Estimate::Points => estimates::points(&items, &found, store, &index, names)?,
        _ => HashMap::new(),
    };
    let estimates = estimates::estimates(&items, plan, &points, &index, names);
    let places: HashMap<u64, usize> = items.iter().enumerate().map(|(at, id)| (*id, at)).collect();
    let mut work = capacity::work(&items, plan, &places, &estimates, &index, names);
    let left = capacity::left_below(&items, &work, &places, &index);
    let left = match left.is_empty() {
        true => HashMap::new(),
        false => {
            let points = estimates::points(&left, &found, store, &index, names)?;
            estimates::estimates(&left, plan, &points, &index, names)
        }
    };
    capacity::count(&mut work, &places, &left, &index, names);
    let sprints: Vec<Sprint> = names.sprints().into_iter().map(|(it, _)| it).collect();
    let sprint_days = sprint_days(&sprints, zone);
    let warnings = warnings::warnings(&warnings::Look {
        plan,
        items: &items,
        index: &index,
        names,
        spans: &all_spans,
        dependencies: &dependencies,
        today: now.with_timezone(&zone).date_naive(),
        sprint_days: &sprint_days,
    });
    Ok(Opened {
        items,
        index: Arc::new(index),
        spans: all_spans,
        dependencies,
        estimates,
        points,
        warnings,
        waits: found.waits,
        gone: found.gone,
        outside,
        changed,
        work,
        sprint_days,
        found_for: found.teams,
        own_teams: scenario.teams.clone(),
        today: now.with_timezone(&zone).date_naive(),
    })
}

/// A change in a plan next to what is there now. The values are as in
/// [`Change::Field`](crate::edits::Change::Field).
pub struct Reviewed {
    /// Its place. `None` is work for a team of the plan only, which can't be saved.
    pub step: Option<usize>,
    pub item: u64,
    /// What it changes, such as a field.
    pub name: String,
    /// Equal to `now`, unless someone changed it since in Jira or here.
    pub was: Value,
    pub now: Value,
    pub wanted: Value,
    /// The places of the steps that have to go along.
    pub needs: Vec<usize>,
}

/// Every change of a scenario, next to what is there now.
pub fn review(scenario: &Scenario, store: &Store) -> Result<Vec<Reviewed>, StoreError> {
    let db = store.db.unchecked_transaction()?;
    let creates = scenario.places();
    let mut items: HashMap<u64, WorkItem> = HashMap::new();
    let mut all = Vec::with_capacity(scenario.steps.len());
    for (at, step) in scenario.steps.iter().enumerate() {
        let id = step.item;
        let gone = || WorkItem {
            id,
            key: String::new(),
            space_key: String::new(),
            updated: DateTime::UNIX_EPOCH,
            fields: json!({}),
        };
        if !creates.contains_key(&id) && !items.contains_key(&id) {
            items.insert(id, seen_now(&db, id)?.unwrap_or_else(gone));
        }
        let values = values_of(&db, step, items.get(&id))?;
        let mut needs = scenario.with_needs(&[at], &creates);
        needs.retain(|it| *it != at);
        all.push(Reviewed {
            step: Some(at),
            item: id,
            name: name_of(&step.change),
            was: values.was,
            now: values.now,
            wanted: values.wanted,
            needs,
        });
    }
    let teams = scenario.teams.iter().map(|(item, team)| Reviewed {
        step: None,
        item: *item,
        name: "Team".into(),
        was: Value::Null,
        now: Value::Null,
        wanted: json!({"id": team}),
        needs: Vec::new(),
    });
    all.extend(teams);
    Ok(all)
}

fn name_of(change: &Change) -> String {
    let relation = |kind: &Value, outward: bool| {
        let side = if outward { "outward" } else { "inward" };
        kind[side].as_str().unwrap_or_default().to_string()
    };
    match change {
        Change::Status { .. } => "Status".into(),
        Change::Assignee { .. } => "Assignee".into(),
        Change::Field { name, .. } | Change::Items { name, .. } => name.clone(),
        Change::Estimate { .. } => "Estimate".into(),
        Change::Link { kind, outward, .. } | Change::Unlink { kind, outward, .. } => {
            relation(kind, *outward)
        }
        // Such as "New Epic".
        change => change.words(),
    }
}

/// How a plan is written down. A file has this too, with the site in it.
fn write_plan(plan: &Plan) -> Result<String, StoreError> {
    let saved = json!({"version": VERSION, "plan": plan});
    Ok(saved.to_string())
}

fn read_plan(id: &str, text: &str) -> Result<Plan, PlanError> {
    let saved: Value = serde_json::from_str(text).map_err(|_| PlanError::Damaged)?;
    let mut plan = plan_in(saved)?;
    plan.id = id.into();
    plan.checked().ok_or(PlanError::Damaged)
}

fn plan_in(mut saved: Value) -> Result<Plan, PlanError> {
    match saved["version"].as_u64() {
        Some(VERSION) => {}
        Some(newer) if newer > VERSION => return Err(PlanError::Newer),
        _ => return Err(PlanError::Damaged),
    }
    serde_json::from_value(saved["plan"].take()).map_err(|_| PlanError::Damaged)
}

/// Every setting with a plan, by the id of the plan.
fn stored(db: &Connection) -> Result<Vec<(String, String)>, StoreError> {
    let sql = "SELECT substr(name, length(?1) + 1), value FROM setting
               WHERE substr(name, 1, length(?1)) = ?1 ORDER BY name";
    let mut query = db.prepare_cached(sql)?;
    let rows = query.query_map([PLAN], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Changes a plan as part of something larger that is saved. One that can't be read stays as it is.
fn change_stored<T, E: std::convert::From<StoreError>>(
    saving: &Transaction,
    id: &str,
    change: impl FnOnce(&mut Plan) -> Result<T, E>,
) -> Result<T, E> {
    let name = format!("{PLAN}{id}");
    let text = read_setting(saving, &name)?.ok_or(StoreError::Damaged)?;
    let mut plan = read_plan(id, &text).map_err(|error| match error {
        PlanError::Store(error) => error,
        _ => StoreError::Damaged,
    })?;
    let result = change(&mut plan)?;
    plan.id = id.into();
    let plan = plan.checked().ok_or(StoreError::Damaged)?;
    set_setting(saving, &name, &write_plan(&plan)?)?;
    Ok(result)
}

impl Store {
    /// Reads a plan, changes it and writes it, with nothing else in between. An error when the plan
    /// is gone or can't be read. Make a new one with [`Store::add_plan`].
    pub fn change_plan<T>(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Plan) -> T,
    ) -> Result<T, StoreError> {
        let saving = self.change()?;
        let result = change_stored(&saving, id, |plan| Ok::<T, StoreError>(change(plan)))?;
        saving.commit()?;
        Ok(result)
    }

    /// Saves a new plan. Never writes over another one.
    pub fn add_plan(&mut self, plan: &Plan) -> Result<(), StoreError> {
        let saving = self.change()?;
        let name = format!("{PLAN}{}", plan.id);
        let plan = plan.clone().checked().ok_or(StoreError::Damaged)?;
        if read_setting(&saving, &name)?.is_some() {
            return Err(StoreError::Damaged);
        }
        set_setting(&saving, &name, &write_plan(&plan)?)?;
        Ok(saving.commit()?)
    }

    /// Every plan, by its id. One that is damaged or from a newer Jirst keeps its text, and nothing
    /// ever writes over it.
    #[allow(clippy::type_complexity)]
    pub fn plans(&self) -> Result<Vec<(String, Result<Plan, PlanError>)>, StoreError> {
        let read = |(id, text): (String, String)| {
            let plan = read_plan(&id, &text);
            (id, plan)
        };
        Ok(stored(&self.db)?.into_iter().map(read).collect())
    }

    /// Deletes a plan for good, with how someone looks at it and their saved views.
    pub fn delete_plan(&mut self, id: &str) -> Result<(), StoreError> {
        let saving = self.change()?;
        delete(&saving, id)?;
        Ok(saving.commit()?)
    }

    /// Deletes the plans that were in the trash for 60 days.
    pub fn empty_trash(&mut self, now: DateTime<Utc>) -> Result<(), StoreError> {
        let saving = self.change()?;
        for (id, text) in stored(&saving)? {
            if let Ok(plan) = read_plan(&id, &text)
                && let PlanState::Trash(since) = plan.state
                && now - since > TRASH_KEEPS
            {
                delete(&saving, &id)?;
            }
        }
        Ok(saving.commit()?)
    }

    /// Makes pending edits of the chosen steps of a scenario, with the new work items that they
    /// need, and takes them out of the plan. All or nothing. The other scenarios keep what they
    /// have of a new work item, as changes of the one that is saved now.
    pub fn save_scenario(
        &mut self,
        plan: &str,
        scenario: usize,
        steps: &[usize],
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        let saving = self.change()?;
        change_stored(&saving, plan, |plan| {
            take_out(&saving, plan, scenario, steps, now)
        })?;
        Ok(saving.commit()?)
    }
}

fn delete(saving: &Transaction, id: &str) -> Result<(), StoreError> {
    let sql = "DELETE FROM setting WHERE name IN (?1, ?2, ?3)";
    let names = [PLAN, PLAN_VIEW, PLAN_VIEWS].map(|it| format!("{it}{id}"));
    saving.execute(sql, names)?;
    Ok(())
}

fn take_out(
    saving: &Transaction,
    plan: &mut Plan,
    at: usize,
    steps: &[usize],
    now: DateTime<Utc>,
) -> Result<(), EditError> {
    let scenario = plan.scenarios.get_mut(at).ok_or(StoreError::Damaged)?;
    let chosen: HashSet<usize> = scenario
        .with_needs(steps, &scenario.places())
        .into_iter()
        .collect();
    let mut out = scenario.clone();
    let mut failed = None;
    out.rebuild(|at, step| match chosen.contains(&at) {
        true => to_save(saving, step)
            .unwrap_or_else(|error| {
                failed = Some(error);
                None
            })
            .into_iter()
            .collect(),
        false => Vec::new(),
    });
    if let Some(error) = failed {
        return Err(error);
    }
    let creates: HashSet<u64> = out.creates().collect();
    add_steps(saving, out.steps, now)?;
    scenario.rebuild(|at, step| match chosen.contains(&at) {
        true => Vec::new(),
        false => vec![step],
    });
    for (place, other) in plan.scenarios.iter_mut().enumerate() {
        if place != at {
            for id in &creates {
                other.leave_create(saving, *id)?;
            }
        }
    }
    Ok(())
}

impl Scenario {
    /// Another scenario saved this new work item. What differs here stays as changes of it.
    fn leave_create(&mut self, saving: &Transaction, id: u64) -> Result<(), StoreError> {
        let is_it = |step: &&Step| is_create(step) && step.item == id;
        let Some(Change::Create(ours)) = self.steps.iter().find(is_it).map(|it| &it.change) else {
            return Ok(());
        };
        let step = |change| Step {
            item: id,
            change,
            after: Vec::new(),
        };
        let changes = differences(saving, id, ours)?;
        // What changes later is changed there, from what was saved.
        let (mut later, mut here): (Vec<Step>, Vec<Step>) =
            changes.into_iter().map(step).partition(|new| {
                let mut others = self.steps.iter().filter(|old| !is_it(old));
                others.any(|old| new.is_about(old))
            });
        self.rebuild(|_, old| {
            if is_create(&old) && old.item == id {
                return std::mem::take(&mut here);
            }
            let first = later.iter().position(|new| new.is_about(&old));
            match first.map(|at| later.remove(at)) {
                Some(new) => {
                    let after = old.after;
                    let merged = new.then(old.change);
                    merged.map(|it| Step { after, ..it }).into_iter().collect()
                }
                None => vec![old],
            }
        });
        self.had.push(id);
        Ok(())
    }

    fn put_first(&mut self, mut first: Vec<Step>) {
        for step in &mut self.steps {
            step.after.iter_mut().for_each(|at| *at += first.len());
        }
        first.append(&mut self.steps);
        self.steps = first;
    }
}

/// These new work items were discarded, so they go back to the scenarios that still need them.
pub(crate) fn take_back(saving: &Transaction, all: Vec<(u64, NewItem)>) -> Result<(), StoreError> {
    if all.is_empty() {
        return Ok(());
    }
    let gone: HashSet<u64> = all.iter().map(|(id, _)| *id).collect();
    let mut taken: HashSet<u64> = HashSet::new();
    for (id, text) in stored(saving)? {
        // One that can't be read is left alone.
        if !gone.iter().any(|id| text.contains(&id.to_string())) || read_plan(&id, &text).is_err() {
            continue;
        }
        change_stored(saving, &id, |plan| {
            let mut back = HashSet::new();
            for scenario in &mut plan.scenarios {
                back.extend(scenario.take_back(&all));
            }
            let is_left = |id: &u64| !gone.contains(id) || back.contains(id);
            plan.leave_out.items.retain(is_left);
            // A duplicate of the plan waited for it too, and now they are two new work items.
            renew(plan, back.iter().copied().filter(|id| !taken.insert(*id)));
            Ok::<_, StoreError>(())
        })?;
    }
    Ok(())
}

impl Scenario {
    /// Gives the ones that it has again.
    fn take_back(&mut self, all: &[(u64, NewItem)]) -> HashSet<u64> {
        let items: HashMap<u64, &NewItem> = all.iter().map(|(id, new)| (*id, new)).collect();
        let named = self.steps.iter().flat_map(|step| {
            let named = step.change.names().into_iter();
            named.chain((!is_create(step)).then_some(step.item))
        });
        let mut next: Vec<u64> = named.chain(self.had.iter().copied()).collect();
        next.extend(self.teams.keys());
        let has: HashSet<u64> = self.creates().collect();
        // Each with what is above it, which has to come first.
        let mut back: Vec<u64> = Vec::new();
        while let Some(id) = next.pop() {
            let Some(new) = items.get(&id).filter(|_| !has.contains(&id)) else {
                continue;
            };
            back.retain(|it| *it != id);
            // Two that are above each other can't be made, so this ends.
            back.push(id);
            next.extend(new.above());
        }
        back.reverse();
        let creates = back.iter().map(|id| Step {
            item: *id,
            change: Change::Create(items[id].clone()),
            after: Vec::new(),
        });
        self.put_first(creates.collect());
        self.had.retain(|id| !items.contains_key(id));
        for step in &mut self.steps {
            let gone = items
                .keys()
                .filter(|id| !back.contains(id) && !has.contains(id));
            forget_parent(&mut step.change, &gone.copied().collect());
        }
        back.into_iter().collect()
    }
}
