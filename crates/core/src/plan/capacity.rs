//! The teams of a plan, how much they can do and how much is planned for them.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};

use super::{Estimate, Estimated, Opened, Plan, Source};
use crate::{
    board::Sprint,
    edits::Person,
    facts::{Index, Named},
    jql::Names,
    spans::{Span, SprintOrder, named, sprint_days},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanTeam {
    /// Of the team at Atlassian, or `plan:` with something random for one of this plan only.
    pub id: String,
    /// Empty when Jira gave only the id. Work items have the name too.
    pub name: String,
    pub people: Vec<Person>,
    pub style: Style,
    /// Its sprints are those of this board, and work that this finds is for this team.
    pub source: Option<Source>,
    /// How long its sprints are.
    pub weeks: u8,
    /// Points per sprint, or else hours or days per week.
    pub capacity: f64,
    /// Another capacity, by the id of a period. It is for the whole period.
    pub other: BTreeMap<String, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    Sprints,
    Weeks,
}

/// A sprint or a week of a team.
#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    /// Such as `sprint:12`, or its first day.
    pub id: String,
    /// Empty for one that isn't a sprint in Jira.
    pub name: String,
    pub state: PeriodState,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub capacity: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodState {
    /// A week that is over, or a sprint that nobody started and that should have ended.
    Past,
    Closed,
    /// The week of today, or an active sprint.
    Active,
    Future,
    /// After the last sprint in Jira.
    Projected,
}

impl Period {
    /// The id of the sprint in Jira.
    pub fn sprint(&self) -> Option<u64> {
        self.id.strip_prefix("sprint:")?.parse().ok()
    }
}

/// How much smaller than nothing a rest can be because of rounding.
pub(super) const ALMOST: f64 = 1e-6;

fn later(day: NaiveDate, days: u64) -> NaiveDate {
    day.checked_add_days(Days::new(days))
        .unwrap_or(NaiveDate::MAX)
}

impl PlanTeam {
    fn capacity_of(&self, id: &str, weeks: f64, estimate: Estimate) -> f64 {
        let usual = match (estimate, self.style) {
            (Estimate::Points, _) => self.capacity,
            _ => self.capacity * weeks,
        };
        self.other.get(id).copied().unwrap_or(usual).max(0.0)
    }

    /// What one person can do in a period, when `capacity` is what the team can.
    pub(super) fn per_person(&self, capacity: f64) -> f64 {
        capacity / self.people.len().max(1) as f64
    }

    /// The sprints of its board in Jira, and then the ones that would follow. It never ends.
    fn sprints(
        &self,
        estimate: Estimate,
        names: &Names,
        today: NaiveDate,
    ) -> impl Iterator<Item = Period> {
        let board = match &self.source {
            Some(Source::Board(id)) => id.parse().unwrap_or_default(),
            _ => 0,
        };
        let is_its = |sprint: &Sprint| board != 0 && sprint.board == board;
        let mut sprints = names.sprints();
        sprints.retain(|(sprint, _)| is_its(sprint));
        let only: Vec<Sprint> = sprints.iter().map(|(sprint, _)| sprint.clone()).collect();
        let days = sprint_days(&only, names.zone());

        let period = |sprint: &Sprint, closed: bool, (start, end): (NaiveDate, NaiveDate)| {
            let id = format!("sprint:{}", sprint.id);
            // One that ends on the last day before the next one can miss a day.
            let weeks = ((end - start).num_days() + 1) as f64 / 7.0;
            Period {
                capacity: self.capacity_of(&id, weeks.round().max(1.0), estimate),
                id,
                name: sprint.name.clone(),
                state: match closed {
                    true => PeriodState::Closed,
                    false if sprint.active => PeriodState::Active,
                    false if end < today => PeriodState::Past,
                    false => PeriodState::Future,
                },
                start,
                end,
            }
        };
        let dated = sprints.iter().filter_map(|(sprint, closed)| {
            let days = days.get(&sprint.id)?;
            Some(period(sprint, *closed, *days))
        });
        let mut all: Vec<Period> = dated.collect();
        all.sort_by_key(|it| (it.start, it.end));
        for at in 1..all.len() {
            // Someone closed it early.
            let next = all[at].start;
            let before = &mut all[at - 1];
            if before.state == PeriodState::Closed && before.end >= next && before.start < next {
                before.end = next.pred_opt().unwrap_or(next);
            }
        }

        let length = u64::from(self.weeks.max(1)) * 7;
        let last = all.iter().map(|it| it.end).max();
        let mut next = match last {
            Some(last) => later(last, 1),
            None => today.week(names.week_start()).first_day(),
        };
        while later(next, length - 1) < today {
            next = later(next, length);
        }
        let mut follow = move || {
            let days = (next, later(next, length - 1));
            next = later(next, length);
            days
        };
        let undated = sprints
            .iter()
            .filter(|(sprint, closed)| !closed && !days.contains_key(&sprint.id));
        for (sprint, closed) in undated {
            all.push(period(sprint, *closed, follow()));
        }
        let projected = std::iter::repeat_with(move || {
            let (start, end) = follow();
            let id = start.to_string();
            Period {
                capacity: self.capacity_of(&id, (length / 7) as f64, estimate),
                id,
                name: String::new(),
                state: PeriodState::Projected,
                start,
                end,
            }
        });
        all.into_iter().chain(projected)
    }

    /// The weeks from the one with this day. It never ends.
    fn weeks_from(
        &self,
        from: NaiveDate,
        estimate: Estimate,
        names: &Names,
        today: NaiveDate,
    ) -> impl Iterator<Item = Period> {
        let mut next = from.week(names.week_start()).first_day();
        std::iter::repeat_with(move || {
            let (start, end) = (next, later(next, 6));
            next = later(next, 7);
            let id = start.to_string();
            Period {
                capacity: self.capacity_of(&id, 1.0, estimate),
                id,
                name: String::new(),
                state: match () {
                    _ if end < today => PeriodState::Past,
                    _ if start <= today => PeriodState::Active,
                    _ => PeriodState::Future,
                },
                start,
                end,
            }
        })
    }

    /// Every sprint, or the weeks since a while ago, until this many that aren't over.
    pub(super) fn periods_ahead(
        &self,
        count: usize,
        estimate: Estimate,
        names: &Names,
        today: NaiveDate,
    ) -> Vec<Period> {
        let mut left = count;
        let is_near = |it: &Period| {
            let is_ahead = it.end >= today;
            let is_near = !is_ahead || left > 0;
            left -= usize::from(is_ahead && is_near);
            is_near
        };
        match self.style {
            Style::Sprints => self
                .sprints(estimate, names, today)
                .take_while(is_near)
                .collect(),
            Style::Weeks => {
                let back = Days::new(count as u64 * 7);
                let from = today.checked_sub_days(back).unwrap_or(today);
                self.weeks_from(from, estimate, names, today)
                    .take_while(is_near)
                    .collect()
            }
        }
    }
}

/// The periods of a team that have a day from `from` to `to`, by their start.
pub fn periods(
    team: &PlanTeam,
    estimate: Estimate,
    (from, to): (NaiveDate, NaiveDate),
    names: &Names,
    today: NaiveDate,
) -> Vec<Period> {
    let is_before = |it: &Period| it.start <= to && it.start < NaiveDate::MAX;
    let mut all: Vec<Period> = match team.style {
        Style::Sprints => {
            let all = team.sprints(estimate, names, today);
            all.take_while(is_before).collect()
        }
        Style::Weeks => {
            let all = team.weeks_from(from, estimate, names, today);
            all.take_while(is_before).collect()
        }
    };
    all.retain(|it| it.end >= from);
    all
}

/// Work from this long before the first day that matters counts as if it starts there.
pub const BACK: Days = Days::new(3650);
/// How far past the last day it is worked out, because work divides itself over what follows.
pub const AHEAD: Days = Days::new(400);

/// How full a sprint is for a team. `None` when it isn't one of the sprints of that team.
pub fn sprint_load(
    sprint: u64,
    team: &PlanTeam,
    estimate: Estimate,
    opened: &Opened,
    names: &Names,
    today: NaiveDate,
) -> Option<(Period, Load)> {
    let start = names.sprint(&sprint.to_string())?.start?;
    let start = start.with_timezone(&names.zone()).date_naive();
    let days = (
        start.checked_sub_days(BACK).unwrap_or(start),
        start.checked_add_days(AHEAD).unwrap_or(start),
    );
    let all = periods(team, estimate, days, names, today);
    let at = all.iter().position(|it| it.sprint() == Some(sprint))?;
    let load = loads(team, &all, opened).swap_remove(at);
    Some((all[at].clone(), load))
}

/// Divides an estimate: as much in each period as it holds, from the first. With `ends` the last
/// one gets the rest. Without it the parts can be less than the estimate, when it doesn't fit.
pub fn spread(estimate: f64, per_period: &[f64], ends: bool) -> Vec<f64> {
    let mut rest = estimate;
    let mut parts = Vec::new();
    for (at, holds) in per_period.iter().enumerate() {
        if rest <= ALMOST {
            break;
        }
        let is_last = ends && at + 1 == per_period.len();
        let part = if is_last { rest } else { rest.min(*holds) };
        parts.push(part);
        rest -= part;
    }
    parts
}

/// What counts of a work item for the capacity of a team. In the order of [`Opened::items`].
pub(super) struct Work {
    pub level: i64,
    /// The place in the list of the nearest one above it, which always has a higher level. What is
    /// between them isn't in the plan.
    pub parent: Option<usize>,
    pub is_done: bool,
    /// The one it is in now. Only finished work can have a closed one.
    pub sprint: Option<u64>,
    pub team: Option<Arc<str>>,
    /// `None` without an estimate, and when others count for it.
    pub estimate: Option<f64>,
    /// What it has itself.
    own: Option<f64>,
}

/// What is above a work item, also outside the plan.
pub(super) fn above(id: u64, index: &Index, levels: &HashMap<&str, i64>) -> Option<u64> {
    let level = |id: u64| {
        let kind = index.item(id)?.first("issuetype");
        let level = kind.and_then(|it| levels.get(&*it.id)).copied();
        Some(level.unwrap_or_default())
    };
    let parent = index.item(id)?.parent()?;
    (level(parent)? > level(id)?).then_some(parent)
}

/// The work outside the plan that is below epics and higher with an estimate. It is only read when
/// there is any, because most plans have none.
pub(super) fn left_below(
    items: &[u64],
    work: &[Work],
    places: &HashMap<u64, usize>,
    index: &Index,
) -> Vec<u64> {
    let high = items.iter().zip(work);
    let high = high.filter(|(_, work)| work.level > 0 && work.own.is_some());
    let mut next: Vec<u64> = high.map(|(id, _)| *id).collect();
    let mut seen: HashSet<u64> = next.iter().copied().collect();
    let mut left = Vec::new();
    while let Some(id) = next.pop() {
        for child in index.children(id) {
            let has_children = !index.children(*child).is_empty();
            let is_left = !places.contains_key(child);
            if (is_left || has_children) && seen.insert(*child) {
                left.extend(is_left.then_some(*child));
                next.push(*child);
            }
        }
    }
    left
}

/// Every work item of the plan. [`count`] has to follow.
pub(super) fn work(
    items: &[u64],
    plan: &Plan,
    places: &HashMap<u64, usize>,
    estimates: &HashMap<u64, Estimated>,
    index: &Index,
    names: &Names,
) -> Vec<Work> {
    let team_field = names.field_of_type("atlassian-team");
    let fields = ["issuetype", "status", "parent"];
    let [kind, status, parent] = fields.map(|field| index.shared(field));
    let wanted = [
        kind,
        status,
        parent,
        names.sprint_field().and_then(|it| index.shared(it)),
        team_field.and_then(|it| index.shared(it)),
    ];
    let levels = names.levels();
    let order = SprintOrder::new(names);
    let teams = &plan.scenario().teams;
    let see = |id: &u64| {
        let found = index.item(*id).map(|item| item.look_up(&wanted));
        let [kind, status, parent, sprints, team] = found.unwrap_or_default();
        let is_done = named(status)
            .first()
            .is_some_and(|it| names.is_done(&it.id));
        let sprint = match is_done {
            true => order.current(named(sprints)),
            false => open_of(named(sprints), names),
        };
        let own = estimates.get(id).copied().unwrap_or_default();
        let ours = teams.get(id).map(|team| team.as_str().into());
        let work = Work {
            level: named(kind)
                .first()
                .and_then(|it| levels.get(&*it.id))
                .copied()
                .unwrap_or_default(),
            parent: named(parent)
                .first()
                .and_then(|it| places.get(&it.id.parse().ok()?).copied()),
            is_done,
            sprint: sprint.and_then(|it| it.id.parse().ok()),
            team: ours.or_else(|| named(team).first().map(|it| it.id.clone())),
            estimate: own.own.or(own.children),
            own: own.own,
        };
        (work, !named(parent).is_empty())
    };
    let (mut all, has_parent): (Vec<Work>, Vec<bool>) = items.iter().map(see).unzip();
    for at in 0..all.len() {
        let direct = all[at].parent.filter(|up| all[*up].level > all[at].level);
        all[at].parent = match direct {
            None if all[at].level >= 0 && has_parent[at] => {
                nearest(items[at], places, index, &levels)
            }
            direct => direct,
        };
    }
    all
}

/// The place of the first one above it that is in the plan.
fn nearest(
    id: u64,
    places: &HashMap<u64, usize>,
    index: &Index,
    levels: &HashMap<&str, i64>,
) -> Option<usize> {
    let mut up = above(id, index, levels);
    while let Some(id) = up {
        if let Some(at) = places.get(&id) {
            return Some(*at);
        }
        up = above(id, index, levels);
    }
    None
}

/// Takes the estimate away where others count for it. `left` has those of the work outside the
/// plan, from [`left_below`].
pub(super) fn count(
    all: &mut [Work],
    places: &HashMap<u64, usize>,
    left: &HashMap<u64, Estimated>,
    index: &Index,
    names: &Names,
) {
    let levels = names.levels();
    let mut has_below = vec![false; all.len()];
    let with_own = all.iter().filter(|it| it.own.is_some()).map(|it| it.parent);
    let outside = left.iter().filter(|(_, it)| it.own.is_some());
    let outside = outside.map(|(id, _)| nearest(*id, places, index, &levels));
    for mut next in with_own.chain(outside) {
        while let Some(up) = next.filter(|up| !std::mem::replace(&mut has_below[*up], true)) {
            next = all[up].parent;
        }
    }
    for (work, has_below) in all.iter_mut().zip(has_below) {
        work.estimate = match work.level {
            // Its story counts for it.
            ..0 => None,
            0 => work.estimate,
            _ if has_below => None,
            _ => work.own,
        };
    }
}

/// The last one that isn't closed.
pub(super) fn open_of<'a>(sprints: &'a [Named], names: &Names) -> Option<&'a Named> {
    let is_open = |it: &&Named| names.is_closed(&it.id) != Some(true);
    sprints.iter().rfind(is_open)
}

/// The periods of a team, for finding where work is.
pub(super) struct Calendar<'a> {
    pub team: &'a PlanTeam,
    pub periods: &'a [Period],
    by_sprint: HashMap<u64, usize>,
    /// What the team can do in each, and what one person can.
    full: Vec<f64>,
    person: Vec<f64>,
}

impl<'a> Calendar<'a> {
    pub fn new(team: &'a PlanTeam, periods: &'a [Period]) -> Calendar<'a> {
        let sprints = periods.iter().enumerate();
        let full: Vec<f64> = periods.iter().map(|it| it.capacity).collect();
        Calendar {
            team,
            periods,
            by_sprint: sprints
                .filter_map(|(at, it)| Some((it.sprint()?, at)))
                .collect(),
            person: full.iter().map(|it| team.per_person(*it)).collect(),
            full,
        }
    }

    /// How much of work at this level fits in each period.
    pub fn holds(&self, level: i64) -> &[f64] {
        if level > 0 { &self.full } else { &self.person }
    }

    /// Where the first period of this work is, and how much is in that one and the ones after it.
    /// `sprint_days` has the sprints of other boards.
    pub fn parts(
        &self,
        work: &Work,
        span: Option<&Span>,
        sprint_days: &HashMap<u64, (NaiveDate, NaiveDate)>,
    ) -> Option<(usize, Vec<f64>)> {
        let day = |side: Option<(NaiveDate, _)>| side.map(|it| it.0);
        let (start, end) = span.map_or((None, None), |it| (day(it.start), day(it.end)));
        let own = work.sprint.and_then(|it| self.by_sprint.get(&it).copied());
        let (first, end) = match own {
            Some(first) => (first, end),
            None => {
                let other = work.sprint.and_then(|it| sprint_days.get(&it));
                let start = other.map(|it| it.0).or(start).or(end)?;
                let end = end.or(other.map(|it| it.1)).unwrap_or(start).max(start);
                let touches = |it: &Period| it.end >= start && it.start <= end;
                (self.periods.iter().position(touches)?, Some(end))
            }
        };
        let from = &self.periods[first..];
        let last = end.and_then(|end| from.iter().rposition(|it| it.start <= end));
        // When it goes on after these periods, so does the rest.
        let ends = end.is_none_or(|end| self.periods.last().is_none_or(|it| end <= it.end));
        let holds = &self.holds(work.level)[first..=first + last.unwrap_or_default()];
        Some((
            first,
            spread(work.estimate.unwrap_or_default(), holds, ends),
        ))
    }
}

/// The work of a team in one period.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Load {
    /// Without what is done.
    pub planned: f64,
    pub done: f64,
    /// How much of each work item is in `planned`.
    pub items: Vec<(u64, f64)>,
    /// Work that counts in `done`.
    pub finished: Vec<u64>,
    /// Open stories that are in this period only by their dates, while the team has sprints.
    pub no_sprint: Vec<u64>,
    /// Open work without an estimate. Not when what is below it counts.
    pub no_estimate: Vec<u64>,
}

/// How full each of these periods is. Work that starts before the first one counts as if it starts
/// there, so begin with a period early enough.
pub fn loads(team: &PlanTeam, periods: &[Period], opened: &Opened) -> Vec<Load> {
    let calendar = Calendar::new(team, periods);
    let mut loads = vec![Load::default(); periods.len()];
    let has_estimate = |id: &u64| {
        let estimate = opened.estimates.get(id);
        estimate.is_some_and(|it| it.own.is_some() || it.children.is_some())
    };
    for (id, work) in opened.items.iter().zip(&opened.work) {
        if work.level < 0 || work.team.as_deref() != Some(&*team.id) {
            continue;
        }
        let span = opened.spans.get(id);
        let Some((first, parts)) = calendar.parts(work, span, &opened.sprint_days) else {
            continue;
        };
        for (part, load) in parts.iter().zip(&mut loads[first..]) {
            match work.is_done {
                true => {
                    load.done += part;
                    load.finished.push(*id);
                }
                false => {
                    load.planned += part;
                    load.items.push((*id, *part));
                }
            }
        }
        if work.is_done {
            continue;
        }
        let load = &mut loads[first];
        if work.level == 0 && work.sprint.is_none() && team.style == Style::Sprints {
            load.no_sprint.push(*id);
        }
        if work.estimate.is_none() && !has_estimate(id) {
            load.no_estimate.push(*id);
        }
    }
    loads
}
