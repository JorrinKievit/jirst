//! What someone sees of a plan: which work, in which lanes, and how far it is.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::{Opened, Plan};
use crate::{
    edits::Step,
    facts::{Fact, Facts, Index, Named},
    jql::Names,
    query::Basic,
    rows::Lanes,
    spans::{DateRules, From, Span},
    timeline::{By, Dependencies, DragFrom, clear},
};

/// What to group and colour by for the team that work is for in the plan. That can be a team of
/// the plan only, so it isn't always in a field.
pub const TEAM: &str = "plan:team";

/// What a plan can filter on besides fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanFilter {
    pub levels: Vec<i8>,
    /// By id. An empty one is work without a version, and the same for teams.
    pub versions: Vec<String>,
    pub teams: Vec<String>,
    pub dependencies: Option<ByDependency>,
    pub warnings: bool,
    /// Work on at least one day from the first to the last.
    pub dates: Option<(NaiveDate, NaiveDate)>,
    /// Work in a sprint that hasn't started.
    pub future_sprints: bool,
    /// Only these. For another part of the plan that shows its work on the timeline.
    pub only: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ByDependency {
    Any,
    Late,
    /// This one, what blocks it and what it blocks.
    Of(u64),
}

/// How far the work below a work item is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    /// Work items, on every level below it.
    pub done: usize,
    pub all: usize,
    /// The same in the estimate of the plan. A story counts for its sub-tasks, and an epic only
    /// when nothing below it has an estimate.
    pub estimate_done: f64,
    pub estimate: f64,
    /// How many work items don't have one and should.
    pub without: usize,
}

/// What a date of several work items becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateTo {
    Keep,
    Clear,
    /// The first start or the last end of what is directly below each.
    Children,
    Day(NaiveDate),
}

impl Opened {
    /// The team that each work item is for. A sub-task without one goes with its story.
    pub fn teams(&self, plan: &Plan, names: &Names) -> HashMap<u64, Named> {
        let field = names.field_of_type("atlassian-team").unwrap_or_default();
        let ours = plan.teams.iter().filter(|it| !it.name.is_empty());
        let ours: HashMap<&str, &str> = ours.map(|it| (&*it.id, &*it.name)).collect();
        let all = self.items.iter().zip(&self.work);
        let all = all.filter_map(|(item, work)| {
            let story = work.parent.filter(|_| work.level < 0);
            let (item_with_it, id) = match (&work.team, story) {
                (Some(team), _) => (*item, team),
                (None, Some(at)) => (self.items[at], self.work[at].team.as_ref()?),
                _ => return None,
            };
            let name = ours.get(&**id).map(|it| (*it).into()).or_else(|| {
                let team = self.index.item(item_with_it)?.first(field)?;
                (team.id == *id).then(|| team.name.clone())
            });
            let name = name.unwrap_or_else(|| "A team that isn't here".into());
            let id = id.clone();
            Some((*item, Named { id, name }))
        });
        all.collect()
    }

    /// The sprint of each work item. A sub-task without one goes with its story.
    fn sprints(&self) -> impl Iterator<Item = (u64, u64)> {
        self.items.iter().zip(&self.work).filter_map(|(id, work)| {
            let story = work.parent.filter(|_| work.level < 0);
            let of_story = || self.work[story?].sprint;
            Some((*id, work.sprint.or_else(of_story)?))
        })
    }
}

impl PlanFilter {
    pub fn is_empty(&self) -> bool {
        *self == PlanFilter::default()
    }
}

/// The work that these filters leave. `None` without any, and an error with the part that only Jira
/// can answer. Jira doesn't know the changes of a plan, so it isn't asked. `is_wrong` says whether
/// a work item has a warning, and `links` are the ones that show.
pub fn narrow(
    (filter, basic): (&PlanFilter, &Basic),
    opened: &Opened,
    links: &Dependencies,
    plan: &Plan,
    names: &Names,
    is_wrong: impl Fn(u64) -> bool,
    now: DateTime<Utc>,
) -> Result<Option<HashSet<u64>>, String> {
    let words = basic.text.to_lowercase();
    let words: Vec<&str> = words.split_whitespace().collect();
    if filter.is_empty() && basic.fields.is_empty() && words.is_empty() {
        return Ok(None);
    }
    let fields = Basic {
        fields: basic.fields.clone(),
        ..Basic::default()
    };
    let fields = fields.to_query();
    let bound = match basic.fields.is_empty() {
        true => None,
        false => Some(
            fields
                .bind(names, &opened.index, now)
                .map_err(|it| it.part)?,
        ),
    };
    let teams = match filter.teams.is_empty() {
        true => HashMap::new(),
        false => opened.teams(plan, names),
    };
    let future = match filter.future_sprints {
        true => {
            let all = names.sprints().into_iter();
            let future = all.filter(|(sprint, is_closed)| !is_closed && !sprint.active);
            let future: HashSet<u64> = future.map(|(sprint, _)| sprint.id).collect();
            let all = opened.sprints();
            all.filter(|(_, sprint)| future.contains(sprint))
                .map(|(id, _)| id)
                .collect()
        }
        false => HashSet::new(),
    };
    let linked = filter.dependencies.map(|by| {
        let links = links.inside.iter().chain(&links.outside);
        let links = links.filter(|it| match by {
            ByDependency::Any => true,
            ByDependency::Late => it.late,
            ByDependency::Of(id) => it.from == id || it.to == id,
        });
        let mut all: HashSet<u64> = links.flat_map(|it| [it.from, it.to]).collect();
        if let ByDependency::Of(id) = by {
            all.insert(id);
        }
        all
    });
    let only: HashSet<u64> = filter.only.iter().copied().collect();
    let fits = |item: &Facts, level: i64| {
        let id = item.id;
        let is_in = |ids: &[String], id: &str| ids.iter().any(|it| it == id);
        let versions = item.items("fixVersions");
        (filter.levels.is_empty() || filter.levels.iter().any(|it| i64::from(*it) == level))
            && (filter.versions.is_empty()
                || versions.iter().any(|it| is_in(&filter.versions, &it.id))
                || versions.is_empty() && is_in(&filter.versions, ""))
            && (filter.teams.is_empty()
                || is_in(&filter.teams, teams.get(&id).map_or("", |it| &*it.id)))
            && (only.is_empty() || only.contains(&id))
            && linked.as_ref().is_none_or(|it| it.contains(&id))
            && (!filter.warnings || is_wrong(id))
            && (!filter.future_sprints || future.contains(&id))
            && filter
                .dates
                .is_none_or(|days| touches(opened.spans.get(&id), days))
            && has_words(item, &words)
            && bound.as_ref().is_none_or(|it| it.matches(item))
    };
    let all = opened.items.iter().zip(&opened.work);
    let left = all.filter(|(id, work)| {
        let item = opened.index.item(**id);
        item.is_some_and(|item| fits(item, work.level))
    });
    Ok(Some(left.map(|(id, _)| *id).collect()))
}

/// One without any date is on no day.
fn touches(span: Option<&Span>, (from, to): (NaiveDate, NaiveDate)) -> bool {
    let Some(span) = span else { return false };
    let day = |side: Option<(NaiveDate, _)>| side.map(|it| it.0);
    let (start, end) = (day(span.start), day(span.end));
    let sides = start.or(end).zip(end.or(start));
    sides.is_some_and(|(start, end)| start.min(end) <= to && start.max(end) >= from)
}

fn has_words(item: &Facts, words: &[&str]) -> bool {
    if words.is_empty() {
        return true;
    }
    let summary = match item.get("summary") {
        Some(Fact::Text(summary)) => summary.to_lowercase(),
        _ => String::new(),
    };
    let key = item.key.to_lowercase();
    let has = |word: &&str| summary.contains(word) || key.contains(word);
    words.iter().all(has)
}

/// Everything below these that isn't one of them, for "Show full hierarchy".
pub fn whole(matches: &HashSet<u64>, index: &Index) -> HashSet<u64> {
    let mut next: Vec<u64> = matches.iter().copied().collect();
    let mut seen = matches.clone();
    while let Some(id) = next.pop() {
        let below = index.children(id).iter().copied();
        next.extend(below.filter(|id| seen.insert(*id)));
    }
    seen.retain(|id| !matches.contains(id));
    seen
}

/// The lanes of a plan when it is grouped by this. `None` when they are just the values of the
/// field. `groups` has a name for several labels or components, which are written as
/// `labels:urgent` and `components:10001`.
///
/// A sprint with the work of several teams has a lane for each. The id of such a lane is that of
/// the sprint, a `/` and that of the team.
pub fn lanes(
    field: &str,
    groups: &BTreeMap<String, Vec<String>>,
    opened: &Opened,
    plan: &Plan,
    names: &Names,
) -> Option<Lanes> {
    match field {
        TEAM => {
            let teams = opened.teams(plan, names).into_iter();
            let place = team_places(plan);
            Some(in_order(
                teams.map(|(item, team)| (item, (place(&team), team))),
            ))
        }
        "fixVersions" => {
            // Those without a day come last.
            let place = |it: &Named| {
                let day = names.version_dates(&it.id).1;
                (day.is_none(), day, it.name.to_lowercase())
            };
            Some(of_field(field, opened, |it| (place(it), it.clone())))
        }
        "labels" | "components" => {
            let start = format!("{field}:");
            let named = |it: &str| {
                let is_it = |of: &&String| of.strip_prefix(&start) == Some(it);
                let all = groups
                    .iter()
                    .filter(move |(_, of)| of.iter().any(|of| is_it(&of)));
                all.map(|(name, _)| name).collect::<Vec<_>>()
            };
            let is_about = |of: &Vec<String>| of.iter().any(|it| it.starts_with(&start));
            if !groups.values().any(is_about) {
                return None;
            }
            let all = opened.items.iter().filter_map(|id| opened.index.item(*id));
            let all = all.flat_map(|item| {
                let values = item.items(field).iter().flat_map(|value| {
                    let own = ((1, value.name.to_lowercase()), value.clone());
                    let groups = named(&value.id).into_iter().map(|name| {
                        let group = Named {
                            id: format!("group/{name}").into(),
                            name: name.as_str().into(),
                        };
                        ((0, name.to_lowercase()), group)
                    });
                    let groups: Vec<_> = groups.collect();
                    match groups.is_empty() {
                        true => vec![own],
                        false => groups,
                    }
                });
                values.map(|it| (item.id, it)).collect::<Vec<_>>()
            });
            Some(in_order(all))
        }
        field if names.sprint_field() == Some(field) => Some(by_sprint(opened, plan, names)),
        _ => None,
    }
}

/// Those of the plan in its order, and then the others by name.
fn team_places(plan: &Plan) -> impl Fn(&Named) -> (usize, String) {
    let all = plan.teams.iter().enumerate();
    let all: HashMap<String, usize> = all.map(|(at, it)| (it.id.clone(), at)).collect();
    move |team| {
        let at = all.get(&*team.id).copied().unwrap_or(usize::MAX);
        (at, team.name.to_lowercase())
    }
}

fn by_sprint(opened: &Opened, plan: &Plan, names: &Names) -> Lanes {
    let teams = opened.teams(plan, names);
    let known = names.sprints().into_iter().enumerate();
    let known: HashMap<u64, (usize, String)> = known
        .map(|(at, (sprint, _))| (sprint.id, (at, sprint.name)))
        .collect();
    let mut teams_in: HashMap<u64, HashSet<Option<&str>>> = HashMap::new();
    for (item, sprint) in opened.sprints() {
        let team = teams.get(&item).map(|it| &*it.id);
        teams_in.entry(sprint).or_default().insert(team);
    }
    let place = team_places(plan);
    in_order(opened.sprints().map(|(item, id)| {
        let (at, name) = match known.get(&id) {
            Some((at, name)) => (*at, name.clone()),
            None => (usize::MAX, format!("Sprint {id}")),
        };
        if teams_in.get(&id).is_none_or(|it| it.len() < 2) {
            let (id, name) = (id.to_string().into(), name.into());
            return (item, ((at, None), Named { id, name }));
        }
        let team = teams.get(&item);
        let (team_id, team_name) = team.map_or(("", "no team"), |it| (&it.id, &it.name));
        let lane = Named {
            id: format!("{id}/{team_id}").into(),
            name: format!("{name}, {team_name}").into(),
        };
        let last = (usize::MAX, String::from(char::MAX));
        (item, ((at, Some(team.map_or(last, &place))), lane))
    }))
}

fn of_field<P: Ord>(
    field: &str,
    opened: &Opened,
    lane: impl Fn(&Named) -> (P, Named) + Copy,
) -> Lanes {
    let all = opened.items.iter().filter_map(|id| opened.index.item(*id));
    in_order(all.flat_map(|item| {
        let values = item.items(field).iter();
        values.map(move |it| (item.id, lane(it)))
    }))
}

/// Makes lanes of the work items with their lane, by the place of that one.
fn in_order<P: Ord>(all: impl Iterator<Item = (u64, (P, Named))>) -> Lanes {
    let mut found: HashMap<_, (P, Named, Vec<u64>)> = HashMap::new();
    for (item, (place, lane)) in all {
        let lane = found
            .entry(lane.id.clone())
            .or_insert_with(|| (place, lane, Vec::new()));
        // Two labels of one group are one lane.
        if lane.2.last() != Some(&item) {
            lane.2.push(item);
        }
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by(|a, b| (&a.0, &a.1.id).cmp(&(&b.0, &b.1.id)));
    let mut lanes = Lanes::default();
    for (at, (_, lane, items)) in found.into_iter().enumerate() {
        lanes.all.push(lane);
        for item in items {
            lanes.of.entry(item).or_default().push(at);
        }
    }
    lanes
}

/// How far each work item is that has something below it. Filters don't change it.
pub fn progress(opened: &Opened) -> HashMap<u64, Progress> {
    /// What a work item is worth to the one above it, and how much of that is done.
    #[derive(Clone, Copy, Default)]
    struct Below {
        progress: Progress,
        has_estimate: bool,
    }
    let work = &opened.work;
    let mut below: Vec<Below> = vec![Below::default(); work.len()];
    // Something above always has a higher level, so this goes from the bottom up.
    let mut order: Vec<usize> = (0..work.len()).collect();
    order.sort_by_key(|at| work[*at].level);
    for at in order {
        let Some(parent) = work[at].parent else {
            continue;
        };
        let (one, own) = (&work[at], opened.estimates.get(&opened.items[at]));
        let own = own.and_then(|it| it.own);
        let Below {
            progress: mine,
            has_estimate,
        } = below[at];
        // An epic only counts when nothing below it does.
        let own = own.filter(|_| one.level <= 0 || !has_estimate);
        let (estimate, estimate_done) = match own {
            Some(own) => (own, 0.),
            None => (mine.estimate, mine.estimate_done),
        };
        let is_estimated = own.is_some() || has_estimate;
        let up = &mut below[parent];
        up.progress.done += mine.done + usize::from(one.is_done);
        up.progress.all += mine.all + 1;
        up.progress.estimate += estimate;
        up.progress.estimate_done += if one.is_done { estimate } else { estimate_done };
        up.progress.without += match () {
            () if own.is_some() => 0,
            // One question for a story, and not one for each of its sub-tasks.
            () if !is_estimated => {
                mine.without
                    .max(1)
                    .min(if one.level > 0 { usize::MAX } else { 1 })
            }
            () => mine.without,
        };
        up.has_estimate |= is_estimated;
    }
    let all = opened.items.iter().zip(below);
    let all = all.filter(|(_, it)| it.progress.all > 0);
    all.map(|(id, it)| (*id, it.progress)).collect()
}

/// What [`set_dates`] gives.
#[derive(Debug, Default, PartialEq)]
pub struct NewDates {
    pub steps: Vec<Step>,
    /// How many stay as they are, because nothing below them has a date to take.
    pub empty: usize,
    /// Those that would start after they end.
    pub backwards: Vec<u64>,
}

/// The changes that give these work items other dates.
pub fn set_dates(
    items: &[u64],
    (start, end): (DateTo, DateTo),
    opened: &Opened,
    rules: &DateRules,
    names: &Names,
) -> NewDates {
    let from = DragFrom {
        spans: &opened.spans,
        rules,
        index: &opened.index,
        names,
        sprints: &HashMap::new(),
        by: By::Dates,
    };
    // ponytail: without a date of its own, an epic can also get one of its sprint or release. That can
    // still put its start after its end, which Jira takes too.
    let mut next = rules.parents.iter().filter(|it| **it != From::Own);
    let by_children = next.next() == Some(&From::Children);
    let mut all = NewDates::default();
    for id in items {
        let Some(item) = opened.index.item(*id) else {
            continue;
        };
        let below = opened.index.children(*id).iter();
        let below: Vec<&Span> = below.filter_map(|id| opened.spans.get(id)).collect();
        let first = below.iter().filter_map(|it| Some(it.start?.0)).min();
        let last = below.iter().filter_map(|it| Some(it.end?.0)).max();
        let own = opened.spans.get(id);
        let mut days = [
            own.and_then(|it| Some(it.start?.0)),
            own.and_then(|it| Some(it.end?.0)),
        ];
        let (mut steps, mut is_empty) = (Vec::new(), false);
        for (to, field, of_children, is_start) in [
            (start, &rules.start, first, true),
            (end, &rules.end, last, false),
        ] {
            let day = match to {
                DateTo::Keep => continue,
                DateTo::Clear => {
                    days[usize::from(!is_start)] = of_children.filter(|_| by_children);
                    steps.extend(clear(*id, is_start, !is_start, &from));
                    continue;
                }
                DateTo::Children => of_children,
                DateTo::Day(day) => Some(day),
            };
            match day {
                Some(day) => days[usize::from(!is_start)] = Some(day),
                None => is_empty = true,
            }
            steps.extend(day.and_then(|day| from.to_day(item, field, day)));
        }
        all.empty += usize::from(is_empty && steps.is_empty());
        let is_backwards = matches!(days, [Some(start), Some(end)] if start > end);
        // It can have been so already.
        if is_backwards && !steps.is_empty() {
            all.backwards.push(*id);
        }
        all.steps.extend(steps);
    }
    all
}
