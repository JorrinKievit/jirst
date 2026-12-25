//! A place in time for work that has an estimate. The rules are under task 2 of
//! `docs/superpowers/plans/2026-12-24-32-plans.md`.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::NaiveDate;
use serde_json::{Value, json};

use super::{
    Opened, Period, PeriodState, Plan, PlanChange, Style,
    capacity::{ALMOST, Calendar, Work, above, open_of, spread},
};
use crate::{
    board::Sprint,
    edits::{Change, Step},
    facts::{Fact, Facts, Index, Named},
    jql::Names,
    spans::{DateRules, Dates, Span, spans},
    timeline::{By, DragFrom, TimelineView},
};

/// How many periods from today the schedule goes.
const FURTHEST: usize = 104;

/// What the schedule may change, next to dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub sprint: Overwrite,
    pub team: Overwrite,
    pub version: Overwrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overwrite {
    Never,
    WhenEmpty,
    Always,
}

pub struct Schedule {
    pub change: PlanChange,
    /// Work that got no place. Sub-tasks aren't in it, because they go with their story.
    pub left: Vec<(u64, Why)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Done,
    InActiveSprint,
    /// It waits for itself, by way of these.
    Circle(Vec<u64>),
    /// This one got no place either.
    WaitsFor(u64),
    /// It has none, or one that isn't in the plan.
    NoTeam,
    /// It has no dates either.
    NoEstimate,
    NoCapacity,
    /// It would end more than 104 periods from today.
    TooFar,
}

/// Where the schedule puts something.
#[derive(Clone, Copy)]
struct Put {
    team: usize,
    first: usize,
    last: usize,
}

#[derive(Clone)]
enum State {
    /// The schedule finds a place for it, for this team.
    Open(usize),
    /// It stays where it is, if it is anywhere.
    Kept,
    Left(Why),
    Put(Put),
}

/// One work item that another one waits for.
#[derive(Clone, Copy)]
struct Wait {
    on: u64,
    /// It blocks this one itself, and not something above it.
    direct: bool,
}

/// The days of a work item with everything below it.
#[derive(Clone, Copy, Default)]
struct Reach {
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    /// Something in it got no place.
    without: Option<u64>,
}

/// Gives work the first place where its team has room. Without `chosen` that is all work, and
/// otherwise the rest stays where it is.
pub fn schedule(
    plan: &Plan,
    opened: &Opened,
    chosen: Option<&[u64]>,
    allowed: &Allowed,
    names: &Names,
    today: NaiveDate,
) -> Schedule {
    let ahead = |team: &super::PlanTeam| team.periods_ahead(FURTHEST, plan.estimate, names, today);
    let periods: Vec<Vec<Period>> = plan.teams.iter().map(ahead).collect();
    let calendars = plan.teams.iter().zip(&periods);
    let calendars: Vec<Calendar> = calendars
        .map(|(it, days)| Calendar::new(it, days))
        .collect();
    let mut sprint_days = opened.sprint_days.clone();
    for period in periods.iter().flatten() {
        // Those of the calendar, also for a sprint that has no dates yet.
        let days = (period.start, period.end);
        sprint_days.extend(period.sprint().map(|id| (id, days)));
    }
    let rules = plan.dates.rules(names);
    let graph = Graph::new(opened, names);
    let sprints = names.sprints().into_iter().map(|(it, _)| (it.id, it));
    let mut run = Run {
        plan,
        opened,
        allowed,
        names,
        today,
        sprints: sprints.collect(),
        levels: names.levels(),
        dates: Dates::new(&rules, names, names.zone()),
        calendars,
        sprint_days,
        graph,
        states: Vec::new(),
    };
    run.states = run.first_states(chosen);
    // What got no place stays where it was, and that takes room from what came before it.
    while !run.place_all() {}
    let change = run.changes(&rules);
    let is_chosen = run.is_chosen(chosen);
    let left = run.graph.order.iter().filter_map(|at| {
        let State::Left(why) = &run.states[*at] else {
            return None;
        };
        is_chosen[*at].then(|| (opened.items[*at], why.clone()))
    });
    Schedule {
        left: left.collect(),
        change,
    }
}

/// Which work waits for what. Everything is by its place in [`Opened::items`].
struct Graph {
    places: HashMap<u64, usize>,
    /// The story of a sub-task, and everything else itself.
    host: Vec<usize>,
    subtasks: HashMap<usize, Vec<usize>>,
    /// Without sub-tasks, for epics and higher.
    children: HashMap<usize, Vec<usize>>,
    waits: Vec<Vec<Wait>>,
    /// Without sub-tasks that have a story. By rank, but first what something waits for.
    order: Vec<usize>,
    /// What waits for itself, with the others that it goes by.
    circles: HashMap<usize, Vec<u64>>,
}

impl Graph {
    fn new(opened: &Opened, names: &Names) -> Graph {
        let (items, work) = (&opened.items, &opened.work);
        let places: HashMap<u64, usize> =
            items.iter().enumerate().map(|(at, id)| (*id, at)).collect();
        let host = |mut at: usize| {
            while let Some(up) = work[at].parent.filter(|_| work[at].level < 0) {
                at = up;
            }
            at
        };
        let host: Vec<usize> = (0..items.len()).map(host).collect();
        let mut subtasks: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        for (at, host) in host.iter().enumerate() {
            match work[at].parent {
                _ if *host != at => subtasks.entry(*host).or_default().push(at),
                Some(parent) => children.entry(parent).or_default().push(at),
                None => {}
            }
        }

        // By the links themselves, because a story, its sub-task or an epic above it can be outside
        // the plan, and count all the same.
        let index = &opened.index;
        let levels = names.levels();
        let kinds = TimelineView::default().kinds(names);
        let has_arrow = |kind: &str| {
            let mut types = names.link_types();
            types.any(|(id, it)| id == kind && it["inward"] != it["outward"])
        };
        let kinds: Vec<String> = kinds.into_iter().filter(|it| has_arrow(it)).collect();
        let is_subtask = |id: u64| {
            let kind = index.item(id).and_then(|it| it.first("issuetype"));
            kind.is_some_and(|it| levels.get(&*it.id).is_some_and(|level| *level < 0))
        };
        let story_of = |id: u64| {
            let story = is_subtask(id).then(|| above(id, index, &levels));
            story.flatten().unwrap_or(id)
        };
        // The other side of a link can be here before this one.
        let mut known: HashMap<u64, Vec<u64>> = HashMap::new();
        let all = &opened.dependencies;
        for it in all.inside.iter().chain(&all.outside).filter(|it| it.arrow) {
            known.entry(it.to).or_default().push(it.from);
        }
        // What blocks a work item or one of its sub-tasks, and the sub-tasks that it blocks itself.
        // Finished work waits for nothing, and a finished sub-task holds nothing back. A finished
        // story or epic can still do that by what is below it.
        let blockers_of = |id: u64| {
            let (mut blockers, mut own) = (Vec::new(), Vec::new());
            let ours = story_of(id);
            let below = index.children(id).iter().copied();
            let all = below.filter(|id| is_subtask(*id)).chain([id]);
            for to in all.filter(|id| !is_done(*id, index, names)) {
                let links = index.item(to).map_or(&[][..], |it| it.links());
                let links = links.iter().filter(|it| !it.outward);
                let links = links.filter(|it| kinds.iter().any(|kind| **kind == *it.kind));
                let others = known.get(&to).into_iter().flatten().copied();
                for from in links.map(|it| it.other).chain(others) {
                    if is_subtask(from) && is_done(from, index, names) {
                        continue;
                    }
                    // Inside one story, only the story itself can't come first.
                    match story_of(from) {
                        story if story != ours => blockers.push(story),
                        _ if from == ours => own.push(to),
                        _ => {}
                    }
                }
            }
            (blockers, own)
        };

        let mut selves: HashMap<usize, Vec<u64>> = HashMap::new();
        let mut blockers: HashMap<u64, (Vec<u64>, Vec<u64>)> = HashMap::new();
        let mut waits = vec![Vec::new(); items.len()];
        for at in (0..items.len()).filter(|at| host[*at] == *at && !work[*at].is_done) {
            let mut seen = HashSet::new();
            let mut next = Some(items[at]);
            while let Some(up) = next {
                let direct = up == items[at];
                let (blockers, own) = blockers.entry(up).or_insert_with(|| blockers_of(up));
                if direct && !own.is_empty() {
                    selves.entry(at).or_default().extend(&*own);
                }
                for on in blockers {
                    if *on == items[at] {
                        // It blocks what it is a part of.
                        selves.entry(at).or_default().push(up);
                    } else if seen.insert(*on) {
                        waits[at].push(Wait { on: *on, direct });
                    }
                }
                next = above(up, index, &levels);
            }
        }

        let mut graph = Graph {
            places,
            host,
            subtasks,
            children,
            waits,
            order: Vec::new(),
            circles: HashMap::new(),
        };
        graph.sort(opened, names, selves);
        graph
    }

    /// The place of this work item, or when it isn't in the plan, of the first ones below it.
    fn planned(&self, id: u64, index: &Index) -> Vec<usize> {
        let mut found = Vec::new();
        let mut seen = HashSet::from([id]);
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            match self.places.get(&id) {
                Some(at) => found.push(self.host[*at]),
                None => {
                    let below = index.children(id).iter();
                    next.extend(below.filter(|id| seen.insert(**id)));
                }
            }
        }
        found
    }

    /// Fills in `order` and `circles`.
    fn sort(&mut self, opened: &Opened, names: &Names, mut selves: HashMap<usize, Vec<u64>>) {
        let (items, work) = (&opened.items, &opened.work);
        let rank_field = names.field_of_type("gh-lexo-rank").unwrap_or_default();
        let rank = |at: usize| match opened.index.item(items[at])?.get(rank_field) {
            Some(Fact::Text(rank)) => Some(rank.clone()),
            _ => None,
        };
        let rank = |at: usize| {
            let rank = rank(at);
            (rank.is_none(), rank, items[at])
        };
        let ranks: Vec<_> = (0..items.len()).map(rank).collect();
        let top = |mut at: usize| {
            while let Some(up) = work[at].parent {
                at = up;
            }
            at
        };
        let mut nodes: Vec<usize> = (0..items.len())
            .filter(|at| self.host[*at] == *at)
            .collect();
        nodes.sort_by_cached_key(|at| (ranks[top(*at)].clone(), ranks[*at].clone()));
        let mut place = vec![0; items.len()];
        for (it, at) in nodes.iter().enumerate() {
            place[*at] = it;
        }
        let mut next = vec![Vec::new(); items.len()];
        let mut back = vec![Vec::new(); items.len()];
        let mut below: HashMap<u64, Vec<usize>> = HashMap::new();
        for at in &nodes {
            let mut all: Vec<usize> = Vec::new();
            for wait in &self.waits[*at] {
                // Of one outside the plan, what is below it can be in the plan.
                let planned = below.entry(wait.on);
                let planned = planned.or_insert_with(|| self.planned(wait.on, &opened.index));
                if planned.contains(at) {
                    selves.entry(*at).or_default().push(wait.on);
                }
                all.extend(planned.iter().filter(|it| *it != at));
            }
            all.extend(self.children.get(at).into_iter().flatten());
            all.sort_unstable_by_key(|at| place[*at]);
            all.dedup();
            for it in &all {
                back[*it].push(*at);
            }
            next[*at] = all;
        }
        self.order = walk(&nodes, &next, &mut vec![false; items.len()]);

        // Everything that is left to reach against the arrows is in one circle.
        let mut seen = vec![false; items.len()];
        for at in self.order.iter().rev() {
            let circle = walk(&[*at], &back, &mut seen);
            for at in &circle {
                let others = circle.iter().filter(|it| *it != at).map(|it| items[*it]);
                let mut others: Vec<u64> = others.collect();
                others.extend(selves.remove(at).unwrap_or_default());
                if !others.is_empty() {
                    others.sort_unstable();
                    others.dedup();
                    self.circles.insert(*at, others);
                }
            }
        }
    }
}

/// Everything that these lead to, each one after what it leads to itself. Without what was seen.
pub(super) fn walk(from: &[usize], next: &[Vec<usize>], seen: &mut [bool]) -> Vec<usize> {
    let mut order = Vec::new();
    let mut path: Vec<(usize, usize)> = Vec::new();
    for at in from {
        if !std::mem::replace(&mut seen[*at], true) {
            path.push((*at, 0));
        }
        while let Some((at, done)) = path.last_mut() {
            match next[*at].get(*done).copied() {
                Some(to) => {
                    *done += 1;
                    if !std::mem::replace(&mut seen[to], true) {
                        path.push((to, 0));
                    }
                }
                None => {
                    order.push(*at);
                    path.pop();
                }
            }
        }
    }
    order
}

fn is_done(id: u64, index: &Index, names: &Names) -> bool {
    let status = index.item(id).and_then(|it| it.first("status"));
    status.is_some_and(|it| names.is_done(&it.id))
}

struct Run<'a> {
    plan: &'a Plan,
    opened: &'a Opened,
    allowed: &'a Allowed,
    names: &'a Names,
    today: NaiveDate,
    sprints: HashMap<u64, Sprint>,
    levels: HashMap<&'a str, i64>,
    dates: Dates<'a>,
    /// Of each team in the plan.
    calendars: Vec<Calendar<'a>>,
    /// Also of the sprints that have no dates yet.
    sprint_days: HashMap<u64, (NaiveDate, NaiveDate)>,
    graph: Graph,
    /// Of sub-tasks it says nothing.
    states: Vec<State>,
}

impl Run<'_> {
    fn id(&self, at: usize) -> u64 {
        self.opened.items[at]
    }

    fn work(&self, at: usize) -> &Work {
        &self.opened.work[at]
    }

    /// A story is chosen when one of its sub-tasks is.
    fn is_chosen(&self, chosen: Option<&[u64]>) -> Vec<bool> {
        let mut all = vec![chosen.is_none(); self.opened.items.len()];
        for id in chosen.into_iter().flatten() {
            if let Some(at) = self.graph.places.get(id) {
                all[self.graph.host[*at]] = true;
            }
        }
        // One without a story has nothing to go with.
        for (at, work) in self.opened.work.iter().enumerate() {
            all[at] &= work.level >= 0;
        }
        all
    }

    /// Rules 1, 2 and 5.
    fn first_states(&self, chosen: Option<&[u64]>) -> Vec<State> {
        let teams = self.plan.teams.iter().enumerate();
        let teams: HashMap<&str, usize> = teams.map(|(at, team)| (&*team.id, at)).collect();
        let chosen = self.is_chosen(chosen);
        let state = |at: usize| {
            let work = self.work(at);
            let sprint = work.sprint.and_then(|id| self.sprints.get(&id));
            if work.is_done {
                return State::Left(Why::Done);
            }
            if sprint.is_some_and(|it| it.active) {
                return State::Left(Why::InActiveSprint);
            }
            if let Some(others) = self.graph.circles.get(&at) {
                return State::Left(Why::Circle(others.clone()));
            }
            let stays = work.sprint.is_some() && self.allowed.sprint != Overwrite::Always;
            let has_children = self.graph.children.contains_key(&at);
            if !chosen[at] || stays || has_children {
                return State::Kept;
            }
            if work.estimate.is_none() {
                let span = self.opened.spans.get(&self.id(at));
                let has_dates = span.is_some_and(|it| it.start.or(it.end).is_some());
                return match has_dates || work.sprint.is_some() {
                    true => State::Kept,
                    false => State::Left(Why::NoEstimate),
                };
            }
            let team = match &work.team {
                Some(team) => teams.get(&**team).copied(),
                None if self.allowed.team == Overwrite::Never => None,
                None => self.opened.found_for.get(&self.id(at)).copied(),
            };
            match team.filter(|team| *team < self.calendars.len()) {
                Some(team) => State::Open(team),
                None => State::Left(Why::NoTeam),
            }
        };
        (0..self.opened.items.len()).map(state).collect()
    }

    /// What this takes of the room of its team where it is now.
    fn takes(&self, at: usize) -> Option<(usize, usize, Vec<f64>)> {
        let work = self.work(at);
        let is_its = |it: &Calendar| work.team.as_deref() == Some(&*it.team.id);
        let team = self.calendars.iter().position(is_its)?;
        work.estimate?;
        let span = self.opened.spans.get(&self.id(at));
        let (first, parts) = self.calendars[team].parts(work, span, &self.opened.sprint_days)?;
        Some((team, first, parts))
    }

    /// Finds a place for everything that is open. `false` when it has to start again, because
    /// something without a place takes room where it is.
    fn place_all(&mut self) -> bool {
        let before = self.states.clone();
        let periods = self.calendars.iter().map(|it| it.periods);
        let mut free: Vec<Vec<f64>> = periods
            .map(|all| all.iter().map(|it| it.capacity).collect())
            .collect();
        for at in &self.graph.order {
            let stays = !matches!(self.states[*at], State::Open(_));
            if let Some((team, first, parts)) =
                self.takes(*at).filter(|_| stays && !self.work(*at).is_done)
            {
                take(&mut free[team][first..], &parts);
            }
        }
        let mut known = HashMap::new();
        let mut stay: Vec<(usize, Why)> = Vec::new();
        for step in 0..self.graph.order.len() {
            let at = self.graph.order[step];
            let State::Open(team) = self.states[at] else {
                continue;
            };
            match self.find(at, team, &free[team], &mut known) {
                Ok((put, parts)) => {
                    take(&mut free[team][put.first..], &parts);
                    self.states[at] = State::Put(put);
                }
                Err(why) => {
                    let takes = self.takes(at).is_some_and(|(team, first, parts)| {
                        let days = self.calendars[team].periods[first..].iter().zip(&parts);
                        let mut ahead = days.filter(|(it, _)| it.end >= self.today);
                        ahead.any(|(_, part)| *part > 0.0)
                    });
                    if takes {
                        stay.push((at, why.clone()));
                    }
                    self.states[at] = State::Left(why);
                }
            }
        }
        if stay.is_empty() {
            return true;
        }
        // All of them at once, or a full team would need a run for each.
        self.states = before;
        for (at, why) in stay {
            self.states[at] = State::Left(why);
        }
        false
    }

    /// Rules 6, 7 and 8.
    fn find(
        &self,
        at: usize,
        team: usize,
        free: &[f64],
        known: &mut HashMap<u64, Reach>,
    ) -> Result<(Put, Vec<f64>), Why> {
        let waits: Vec<(Wait, Reach)> = self.graph.waits[at]
            .iter()
            .map(|wait| (*wait, self.reach(wait.on, known)))
            .collect();
        if let Some(id) = waits.iter().find_map(|(_, reach)| reach.without) {
            return Err(Why::WaitsFor(id));
        }
        let calendar = &self.calendars[team];
        let periods = calendar.periods;
        let work = self.work(at);
        let holds = calendar.holds(work.level);
        let estimate = work.estimate.unwrap_or_default();
        let is_ahead = |it: &Period| match (calendar.team.style, it.state) {
            (Style::Weeks, _) | (_, PeriodState::Projected) => it.start >= self.today,
            (_, state) => state == PeriodState::Future,
        };
        let has_room = |it: &usize| is_ahead(&periods[*it]) && holds[*it] > 0.0;
        let mut starts = (0..periods.len()).filter(has_room).peekable();
        if starts.peek().is_none() {
            return Err(Why::NoCapacity);
        }
        let is_free = |first: &usize| {
            let period = &periods[*first];
            waits.iter().all(|(wait, reach)| {
                reach.end.is_none_or(|end| end < period.start)
                    || wait.direct && self.shares(wait.on, reach, period)
            })
        };
        for first in starts.filter(is_free) {
            let parts = spread(estimate, &holds[first..], false);
            if parts.iter().sum::<f64>() < estimate - ALMOST {
                // Later there is even less.
                break;
            }
            let mut both = parts.iter().zip(&free[first..]);
            if both.all(|(part, free)| *part <= free + ALMOST || *part <= 0.0) {
                let last = first + parts.len().max(1) - 1;
                return Ok((Put { team, first, last }, parts));
            }
        }
        Err(Why::TooFar)
    }

    /// Whether work can be in this sprint together with what blocks it.
    fn shares(&self, blocker: u64, reach: &Reach, period: &Period) -> bool {
        let Some(sprint) = period.sprint().filter(|_| {
            self.plan.same_period
                && period.state == PeriodState::Future
                && self.allowed.sprint != Overwrite::Never
        }) else {
            return false;
        };
        self.sprint_now(blocker) == Some(sprint)
            && reach.start.is_none_or(|start| start >= period.start)
            && reach.end.is_none_or(|end| end <= period.end)
    }

    /// The open sprint of a work item, after what the schedule did.
    fn sprint_now(&self, id: u64) -> Option<u64> {
        let Some(at) = self.graph.places.get(&id).copied() else {
            let item = self.opened.index.item(id)?;
            // A sub-task goes with its story, also when only the story is in the plan.
            let kind = item.first("issuetype");
            let level = kind.and_then(|it| self.levels.get(&*it.id));
            let story = level.filter(|level| **level < 0);
            let story = story.and_then(|_| above(id, &self.opened.index, &self.levels));
            if let Some(at) = story.and_then(|id| self.graph.places.get(&id).copied())
                && let State::Put(put) = self.states[at]
            {
                return self.sprint_of(at, put);
            }
            let sprints = item.items(self.names.sprint_field()?);
            return open_of(sprints, self.names)?.id.parse().ok();
        };
        match self.states[self.graph.host[at]] {
            State::Put(put) => self.sprint_of(at, put),
            _ => self.work(at).sprint,
        }
    }

    /// Rule 9: the sprint that this gets, or keeps.
    fn sprint_of(&self, at: usize, put: Put) -> Option<u64> {
        match self.allowed.sprint {
            // It has none, or it wouldn't have moved.
            Overwrite::Never => self.work(self.graph.host[at]).sprint,
            _ => self.calendars[put.team].periods[put.first].sprint(),
        }
    }

    /// The first and last day. Sprints of one board can overlap, so the last one can end first.
    fn days(&self, put: &Put) -> (NaiveDate, NaiveDate) {
        let periods = &self.calendars[put.team].periods[put.first..=put.last];
        let first = &periods[0];
        let last = periods.iter().map(|it| it.end).max();
        (first.start, last.unwrap_or(first.end))
    }

    fn reach(&self, id: u64, known: &mut HashMap<u64, Reach>) -> Reach {
        if let Some(reach) = known.get(&id) {
            return *reach;
        }
        let mut reach = Reach::default();
        let mut seen = HashSet::from([id]);
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            let below = self.opened.index.children(id).iter();
            next.extend(below.filter(|id| seen.insert(**id)));
            let (start, end) = match self
                .graph
                .places
                .get(&id)
                .map(|at| (*at, &self.states[*at]))
            {
                Some((at, State::Put(put))) if self.graph.host[at] == at => {
                    let (start, end) = self.days(put);
                    (Some(start), Some(end))
                }
                Some((at, State::Left(why)))
                    if self.graph.host[at] == at
                        && !matches!(why, Why::Done | Why::InActiveSprint) =>
                {
                    reach.without.get_or_insert(id);
                    continue;
                }
                // It has ended, whatever its dates say.
                _ if is_done(id, &self.opened.index, self.names) => continue,
                _ => self.days_of(id),
            };
            reach.start = reach.start.into_iter().chain(start).min();
            reach.end = reach.end.into_iter().chain(end).max();
        }
        known.insert(id, reach);
        reach
    }

    /// Its own days, without its children. When it has none, those of its sprint.
    fn days_of(&self, id: u64) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let Some(item) = self.opened.index.item(id) else {
            return (None, None);
        };
        let sprint = self.sprint_now(id);
        let span = self.dates.alone(item, &self.sprints_with(item, sprint));
        let days = sprint.and_then(|it| self.sprint_days.get(&it).copied());
        let start = span.start.map(|it| it.0).or(days.map(|it| it.0));
        (start, span.end.map(|it| it.0).or(days.map(|it| it.1)))
    }

    /// The sprints of a work item when this is the open one. The closed ones stay.
    fn sprints_with(&self, item: &Facts, open: Option<u64>) -> Vec<Named> {
        let its = item.items(self.names.sprint_field().unwrap_or_default());
        let closed = its
            .iter()
            .filter(|it| self.names.is_closed(&it.id) == Some(true));
        let mut all: Vec<Named> = closed.cloned().collect();
        all.extend(open.map(|id| {
            let id = id.to_string();
            let known = its.iter().find(|it| *it.id == *id).cloned();
            known.unwrap_or_else(|| Named {
                name: "".into(),
                id: id.into(),
            })
        }));
        all
    }

    /// Rules 5, 9, 10 and 11, as steps.
    fn changes(&self, rules: &DateRules) -> PlanChange {
        let no_sprints = HashMap::new();
        let drag = DragFrom {
            spans: &self.opened.spans,
            rules,
            index: &self.opened.index,
            names: self.names,
            sprints: &no_sprints,
            by: By::Dates,
        };
        let sprint_field = self.names.sprint_field();
        let team_field = self.names.field_of_type("atlassian-team");
        let mut change = PlanChange::default();
        // How the work items look with everything but the dates.
        let mut changed: Vec<Facts> = Vec::new();
        let mut all: Vec<(&Facts, Vec<Step>, Put)> = Vec::new();
        for at in &self.graph.order {
            let State::Put(put) = self.states[*at] else {
                continue;
            };
            let id = self.id(*at);
            let Some(item) = self.opened.index.item(id) else {
                continue;
            };
            let calendar = &self.calendars[put.team];
            let mut steps = Vec::new();
            if self.work(*at).team.is_none() {
                let team = calendar.team;
                match team_field.filter(|_| !team.id.starts_with("plan:")) {
                    Some(field) => {
                        let to = json!({"id": team.id, "name": team.name});
                        steps.push(drag.step(item, field, Value::Null, to));
                    }
                    None => change.teams.push((id, Some(team.id.clone()))),
                }
            }
            let mut looks = item.clone();
            let (old, new) = (self.work(*at).sprint, self.sprint_of(*at, put));
            if let Some(field) = sprint_field.filter(|_| old != new) {
                let value = |id: Option<u64>| id.map_or(Value::Null, |id| self.sprint(item, id));
                steps.push(drag.step(item, field, value(old), value(new)));
                put_items(&mut looks, field, self.sprints_with(item, new));
                // They follow their story.
                for sub in self.graph.subtasks.get(at).into_iter().flatten() {
                    if let Some(sub) = self.opened.index.item(self.id(*sub)) {
                        let mut looks = sub.clone();
                        put_items(&mut looks, field, self.sprints_with(sub, new));
                        changed.push(looks);
                    }
                }
            }
            let last = self.days(&put).1;
            if let Some((step, versions)) = self.version(item, last) {
                steps.push(step);
                put_items(&mut looks, "fixVersions", versions);
            }
            changed.push(looks);
            all.push((item, steps, put));
        }
        if all.is_empty() {
            return change;
        }
        let index: Index = self.opened.index.with(changed.into_iter());
        let shown = spans(
            &self.opened.items,
            rules,
            &index,
            self.names,
            self.names.zone(),
        );
        for (item, steps, put) in all {
            change.steps.extend(steps);
            let (first, last) = self.days(&put);
            let span = shown.get(&item.id).cloned().unwrap_or_else(Span::default);
            let sides = [
                (&rules.start, span.start, first),
                (&rules.end, span.end, last),
            ];
            for (field, shows, day) in sides {
                if shows.map(|it| it.0) != Some(day) {
                    change.steps.extend(drag.to_day(item, field, day));
                }
            }
        }
        change
    }

    /// A sprint the way a work item has it.
    fn sprint(&self, item: &Facts, id: u64) -> Value {
        if let Some(sprint) = self.sprints.get(&id) {
            return sprint.in_work_item();
        }
        let its = item.items(self.names.sprint_field().unwrap_or_default());
        let known = its.iter().find(|it| *it.id == *id.to_string());
        let name = known.map_or("", |it| &*it.name);
        json!({"id": id, "name": name, "state": "future"})
    }

    /// Rule 11, with the versions that the work item has after it.
    fn version(&self, item: &Facts, last: NaiveDate) -> Option<(Step, Vec<Named>)> {
        const FIELD: &str = "fixVersions";
        let its = item.items(FIELD);
        let release = |id: &str| self.names.version_dates(id).1;
        let is_early = |it: &&Named| release(&it.id).is_some_and(|day| day < last);
        let may = match self.allowed.version {
            Overwrite::Never => false,
            Overwrite::WhenEmpty => its.is_empty(),
            Overwrite::Always => its.iter().all(|it| is_early(&it)),
        };
        let space = item.first("project").filter(|_| may)?;
        let open = self.names.versions_of(&space.id);
        let open = open.filter(|(_, it)| it["released"] != true && it["archived"] != true);
        let fits = open.filter_map(|(id, json)| {
            let day = release(id).filter(|day| *day >= last)?;
            Some((day, id, json))
        });
        let (_, id, json) = fits.min_by_key(|(day, ..)| *day)?;
        let name = json["name"].as_str().unwrap_or_default();
        let value = |id: &str, name: &str| json!({"id": id, "name": name});
        let step = Step {
            item: item.id,
            change: Change::Items {
                field: FIELD.into(),
                name: self.names.field_name(FIELD).into(),
                add: vec![value(id, name)],
                remove: its.iter().map(|it| value(&it.id, &it.name)).collect(),
            },
            after: Vec::new(),
        };
        let new = Named {
            id: id.into(),
            name: name.into(),
        };
        Some((step, vec![new]))
    }
}

fn take(free: &mut [f64], parts: &[f64]) {
    for (free, part) in free.iter_mut().zip(parts) {
        *free -= part;
    }
}

fn put_items(item: &mut Facts, field: &str, items: Vec<Named>) {
    let mut fields = std::mem::take(&mut item.fields).into_vec();
    let at = fields.binary_search_by(|(id, _)| (**id).cmp(field));
    let fact = (Arc::<str>::from(field), Fact::Items(items.into()));
    match at {
        Ok(at) => fields[at] = fact,
        Err(at) => fields.insert(at, fact),
    }
    item.fields = fields.into();
}
