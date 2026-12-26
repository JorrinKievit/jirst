//! How a plan is going in a period, in numbers.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
    sync::Arc,
};

use chrono::{Days, NaiveDate};

use super::{Load, Opened, Period, Plan, loads, periods};
use crate::{jql::Names, releases::part};

/// How long before a period the work of a team counts for its capacity, in days. Also how far
/// from today the capacity goes at most.
pub const AROUND_TODAY: u64 = 366;

#[derive(Default)]
pub struct Overview {
    /// Open work: without assignee, high priority, late, and blocked.
    pub cards: [Vec<u64>; 4],
    /// To do, in progress and done.
    pub statuses: [Vec<u64>; 3],
    /// Epics and higher.
    pub tops: Vec<Top>,
    /// What others wait for. The worst comes first.
    pub blockers: Vec<Blocker>,
    /// The teams that have work on each level. The highest level comes first.
    pub teams: Vec<TeamWork>,
    /// For each team of the plan, in its order. At most a year around today.
    pub capacity: Vec<Vec<(Period, Load)>>,
}

/// How far a work item is, by everything below it in the plan.
pub struct Top {
    pub item: u64,
    pub level: i64,
    pub below: [Vec<u64>; 3],
}

/// What a team has on one level, by how far it is.
pub struct TeamWork {
    /// The id.
    pub team: Arc<str>,
    pub level: i64,
    pub parts: [Vec<u64>; 3],
}

pub struct Blocker {
    pub item: u64,
    pub holds: Holds,
    /// The open work that waits for it, also through others.
    pub held: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Holds {
    /// It should have been done, or something starts before it is.
    Late,
    /// It waits for something itself, or what waits for it holds up others.
    Chain,
    Later,
}

/// The work that starts or ends on one of these days.
pub fn overview(
    plan: &Plan,
    opened: &Opened,
    dates: &RangeInclusive<NaiveDate>,
    names: &Names,
    today: NaiveDate,
) -> Overview {
    let index = &opened.index;
    let day = |side: Option<(NaiveDate, _)>| side.map(|it| it.0);
    let is_in = |id: u64| {
        let span = opened.spans.get(&id);
        let days = span.map_or([None; 2], |it| [day(it.start), day(it.end)]);
        days.iter().flatten().any(|day| dates.contains(day))
    };
    let is_past = |id: u64| {
        let end = opened.spans.get(&id).and_then(|it| day(it.end));
        end.is_some_and(|end| end < today)
    };
    // Something that isn't here can still hold up work.
    let is_open = |id: u64| index.item(id).is_none_or(|it| part(it, names) != 2);

    let of = &opened.dependencies;
    let links = of.inside.iter().chain(&of.outside);
    let links: Vec<_> = links
        .filter(|it| it.arrow && is_open(it.from) && is_open(it.to))
        .collect();
    let (mut held_by, mut waits) = (HashMap::<u64, Vec<u64>>::new(), HashSet::new());
    for it in &links {
        held_by.entry(it.from).or_default().push(it.to);
        waits.insert(it.to);
    }

    let high = names.priorities().count() / 2;
    let is_high = |id: u64| {
        let priority = index.item(id).and_then(|it| it.first("priority"));
        let place = priority.and_then(|it| names.priority_place(&it.id));
        place.is_some_and(|place| place < high)
    };
    let mut found = Overview::default();
    let mut teams: HashMap<(i64, &Arc<str>), [Vec<u64>; 3]> = HashMap::new();
    let mut below: Vec<[Vec<u64>; 3]> = vec![Default::default(); opened.items.len()];
    for (id, work) in opened.items.iter().zip(&opened.work) {
        let Some(item) = index.item(*id) else {
            continue;
        };
        let part = part(item, names);
        let mut up = work.parent;
        while let Some(at) = up {
            below[at][part].push(*id);
            up = opened.work[at].parent;
        }
        if !is_in(*id) {
            continue;
        }
        found.statuses[part].push(*id);
        if let Some(team) = &work.team {
            teams.entry((work.level, team)).or_default()[part].push(*id);
        }
        let is = [
            item.first("assignee").is_none(),
            is_high(*id),
            is_past(*id),
            waits.contains(id),
        ];
        for (card, _) in found.cards.iter_mut().zip(is).filter(|(_, is)| *is) {
            if part != 2 {
                card.push(*id);
            }
        }
    }
    let all = opened.items.iter().zip(&opened.work).zip(below);
    let tops = all.filter(|((id, work), _)| work.level > 0 && is_in(**id));
    found.tops = tops
        .map(|((id, work), below)| Top {
            item: *id,
            level: work.level,
            below,
        })
        .collect();
    found.tops.sort_by_key(|it| Reverse(it.level));

    let mut seen = HashSet::new();
    for from in links.iter().map(|it| it.from) {
        let direct = &held_by[&from];
        if !seen.insert(from) || !(is_in(from) || direct.iter().any(|it| is_in(*it))) {
            continue;
        }
        // ponytail: looks through the whole chain of each, which only takes long when thousands of
        // work items wait for each other in a row.
        let (mut held, mut known) = (Vec::new(), HashSet::from([from]));
        let mut next = direct.clone();
        while let Some(id) = next.pop() {
            if known.insert(id) {
                held.push(id);
                next.extend(held_by.get(&id).into_iter().flatten());
            }
        }
        let is_late = is_past(from) || links.iter().any(|it| it.from == from && it.late);
        let is_chain = waits.contains(&from) || direct.iter().any(|it| held_by.contains_key(it));
        found.blockers.push(Blocker {
            item: from,
            holds: match (is_late, is_chain) {
                (true, _) => Holds::Late,
                (_, true) => Holds::Chain,
                _ => Holds::Later,
            },
            held,
        });
    }
    let blockers = &mut found.blockers;
    blockers.sort_by_key(|it| (it.holds, Reverse(it.held.len()), it.item));

    let teams = teams.into_iter().map(|((level, team), parts)| TeamWork {
        team: team.clone(),
        level,
        parts,
    });
    found.teams = teams.collect();
    let own = |id: &str| plan.teams.iter().position(|it| it.id == id);
    found.teams.sort_by_cached_key(|it| {
        let place = own(&it.team).unwrap_or(usize::MAX);
        (Reverse(it.level), place, it.team.clone())
    });

    // A period without an end would give a team thousands of weeks.
    let year = Days::new(AROUND_TODAY);
    let near = today.max(*dates.start()).min(*dates.end());
    let from = near.checked_sub_days(year).unwrap_or(near);
    let from = from.max(*dates.start());
    let to = near.checked_add_days(year).unwrap_or(near);
    let to = to.min(*dates.end());
    // Work that began before the period also takes room in it.
    let early = from.checked_sub_days(year).unwrap_or(from);
    let capacity = plan.teams.iter().map(|team| {
        let all = periods(team, plan.estimate, (early, to), names, today);
        let loads = loads(team, &all, opened);
        let both = all.into_iter().zip(loads);
        both.filter(|(period, _)| period.end >= from).collect()
    });
    found.capacity = capacity.collect();
    found
}
