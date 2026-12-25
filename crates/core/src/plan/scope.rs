//! Which work is in a plan, and why other work isn't.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};

use super::{LeaveOut, MOST_ITEMS, Opened, Plan, PlanError, Source};
use crate::{
    board::items_of,
    edits::{Change, is_new},
    facts::{Fact, Facts, Index},
    jql::{Names, parse},
    model::RefKind,
    query,
    store::{Store, StoreError},
};

/// Why a work item isn't in a plan, or is muted there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outside {
    /// No source finds it.
    NoSource,
    /// One of the rules leaves it out, by its name on the screen.
    Rule(&'static str),
    /// Someone took it out.
    ByHand,
}

/// What the sources of a plan find.
#[derive(Default)]
pub(super) struct Found {
    /// Each one once, with the first board that has it.
    pub items: Vec<(u64, Option<String>)>,
    /// The place of each in `items`.
    pub places: HashMap<u64, usize>,
    /// The place of the first team in the plan whose source finds it. Also of work that isn't in
    /// the plan.
    pub teams: HashMap<u64, usize>,
    pub waits: Vec<Source>,
    pub gone: Vec<Source>,
}

/// Goes by the work items as they are without the plan, so what someone changes in the plan stays
/// in it.
pub(super) fn found(
    plan: &Plan,
    store: &Store,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
) -> Result<Found, StoreError> {
    let mut found = Found::default();
    let is_in = |source: &&Source| plan.sources.contains(source);
    let of_teams = plan.teams.iter().filter_map(|team| team.source.as_ref());
    // These only say whose work it is.
    let of_teams = of_teams.filter(|source| !is_in(source));
    for source in plan.sources.iter().chain(of_teams) {
        let is_in = is_in(&source);
        let (kind, id) = source.reference();
        let Some((_, json)) = names.thing(kind, id) else {
            if !found.gone.contains(source) {
                found.gone.push(source.clone());
            }
            continue;
        };
        let ids = match source {
            Source::Space(id) => {
                let in_space = |item: &&Facts| {
                    let space = item.first("project");
                    space.is_some_and(|space| *space.id == **id)
                };
                Some(index.iter().filter(in_space).map(|item| item.id).collect())
            }
            Source::Board(id) => match store.board_settings(id)? {
                Some(settings) => {
                    let answers = store.board_answers(id)?;
                    items_of(&settings, index, names, &answers, now).ok()
                }
                None => None,
            },
            Source::Filter(_) => {
                let jql = json["jql"].as_str().unwrap_or_default();
                let query = parse(jql).ok();
                let here = query.and_then(|query| query::run(&query, names, index, now).ok());
                match here {
                    Some(results) => Some(results.ids),
                    None => store.answer(jql)?.map(|results| results.ids),
                }
            }
        };
        let Some(mut ids) = ids else {
            if !found.waits.contains(source) {
                found.waits.push(source.clone());
            }
            continue;
        };
        ids.retain(|id| index.item(*id).is_some());
        let board = match source {
            Source::Board(id) => Some(id),
            _ => None,
        };
        let mut teams = plan.teams.iter();
        if let Some(team) = teams.position(|it| it.source.as_ref() == Some(source)) {
            for id in &ids {
                let first = found.teams.entry(*id).or_insert(team);
                *first = team.min(*first);
            }
        }
        for id in ids.into_iter().filter(|_| is_in) {
            let at = *found.places.entry(id).or_insert_with(|| {
                found.items.push((id, None));
                found.items.len() - 1
            });
            let first = &mut found.items[at].1;
            if first.is_none() {
                *first = board.cloned();
            }
        }
    }
    Ok(found)
}

/// The work items of the plan, with those that are only there for something below them. `before` is
/// the index without the plan, and `index` the one with it.
pub(super) fn items(
    plan: &Plan,
    found: &Found,
    before: &Index,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
) -> Result<(Vec<u64>, HashMap<u64, Outside>), PlanError> {
    let rules = Rules::new(&plan.leave_out, names, now);
    let scenario = plan.scenario();
    let creates = scenario.steps.iter().filter_map(|step| match step.change {
        Change::Create(_) => Some(step.item),
        _ => None,
    });
    let ours = creates.chain(scenario.had.iter().copied());
    let is_ours = |id: &u64| !rules.by_hand.contains(id) && index.item(*id).is_some();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for id in ours.filter(is_ours) {
        if seen.insert(id) {
            items.push(id);
        }
    }
    for (id, _) in &found.items {
        let item = before.item(*id);
        if item.is_some_and(|item| rules.leave_out(item).is_none()) && seen.insert(*id) {
            items.push(*id);
        }
    }

    // What is above them comes along, also when it's finished or in no source.
    let levels = names.levels();
    let level = |item: &Facts| {
        let kind = item.first("issuetype");
        kind.and_then(|kind| levels.get(&*kind.id)).copied()
    };
    let mut outside = HashMap::new();
    let mut at = 0;
    while let Some(id) = items.get(at).copied() {
        at += 1;
        let item = index.item(id);
        let is_new = |id: &u64| !seen.contains(id);
        let above = item.and_then(|item| {
            let parent = item.parent().filter(is_new)?;
            Some((item, index.item(parent)?))
        });
        let Some((item, parent)) = above else {
            continue;
        };
        let is_above = level(parent).unwrap_or_default() > level(item).unwrap_or_default();
        let rule = rules.leave_out(before.item(parent.id).unwrap_or(parent));
        let is_out = rule.is_some_and(|rule| rule != Outside::Rule(DONE));
        if !is_above || is_out {
            continue;
        }
        seen.insert(parent.id);
        items.push(parent.id);
        let why = match found.places.contains_key(&parent.id) {
            true => rule,
            false => Some(Outside::NoSource),
        };
        outside.extend(why.map(|why| (parent.id, why)));
    }
    match items.len() > MOST_ITEMS {
        true => Err(PlanError::TooMany { items: items.len() }),
        false => Ok((items, outside)),
    }
}

/// Why this work item isn't in the plan, or is only there for something below it. `None` when
/// nothing is in its way, or when there is no work item with this key here. `index` is the one
/// without the plan, which the rules go by.
pub fn why_not(
    plan: &Plan,
    opened: &Opened,
    key: &str,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
) -> Option<Outside> {
    let item = opened.index.by_key(key.trim())?;
    if opened.items.contains(&item.id) {
        return opened.outside.get(&item.id).copied();
    }
    let rules = Rules::new(&plan.leave_out, names, now);
    Some(
        rules
            .leave_out(index.item(item.id).unwrap_or(item))
            .unwrap_or(Outside::NoSource),
    )
}

const DONE: &str = "Done work";

struct Rules<'a> {
    leave_out: &'a LeaveOut,
    by_hand: HashSet<u64>,
    names: &'a Names,
    /// Work that was done before this is left out.
    done_before: Option<DateTime<Utc>>,
}

impl<'a> Rules<'a> {
    fn new(leave_out: &'a LeaveOut, names: &'a Names, now: DateTime<Utc>) -> Rules<'a> {
        let days = leave_out
            .done_after
            .map(|days| TimeDelta::days(days.into()));
        Rules {
            leave_out,
            by_hand: leave_out.items.iter().copied().collect(),
            names,
            done_before: days.and_then(|days| now.checked_sub_signed(days)),
        }
    }

    fn leave_out(&self, item: &Facts) -> Option<Outside> {
        let LeaveOut {
            work_types,
            statuses,
            versions,
            ..
        } = self.leave_out;
        if self.by_hand.contains(&item.id) {
            return Some(Outside::ByHand);
        }
        let is_in = |field: &str, all: &[String]| {
            // Most plans have no such rule, and looking up a field for each work item takes time.
            let value = (!all.is_empty()).then(|| item.first(field)).flatten();
            value.is_some_and(|value| all.iter().any(|id| **id == *value.id))
        };
        if is_in("issuetype", work_types) {
            return Some(Outside::Rule("Work type"));
        }
        if is_in("status", statuses) {
            return Some(Outside::Rule("Status"));
        }
        let its = item.items("fixVersions");
        let is_archived = |id: &str| {
            let version = self.names.thing(RefKind::Version, id);
            version.is_some_and(|(_, json)| json["archived"] == true)
        };
        let is_out = |id: &str| versions.iter().any(|it| it == id) || is_archived(id);
        if !its.is_empty() && its.iter().all(|version| is_out(&version.id)) {
            return Some(Outside::Rule("Release"));
        }
        if let Some(before) = self.done_before
            && let Some(Fact::Time(since)) = item.get("statuscategorychangedate")
            && *since < before
            && self.names.is_done(&item.first("status")?.id)
        {
            return Some(Outside::Rule(DONE));
        }
        None
    }
}

/// The id of the team that does this in the open scenario. `field` is the one with the team.
pub(super) fn team_of<'a>(item: &'a Facts, plan: &'a Plan, field: Option<&str>) -> Option<&'a str> {
    if let Some(team) = plan.scenario().teams.get(&item.id) {
        return Some(team);
    }
    Some(&item.first(field?)?.id)
}

/// Of a list with work items, only those that Jira doesn't have yet.
pub(super) fn only_new(ids: &mut Vec<u64>) {
    ids.retain(|id| is_new(*id));
}
