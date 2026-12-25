//! What can't be right in a plan.

use std::collections::HashMap;

use chrono::NaiveDate;

use super::{Plan, Style, capacity::open_of, scope::team_of};
use crate::{
    facts::{Fact, Index},
    jql::Names,
    spans::{From, Span},
    timeline::Dependencies,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    StartsBeforeParent,
    EndsAfterParent,
    /// Only when the plan takes the end from another field.
    EndsAfterDueDate,
    /// It isn't done, and its end has passed.
    PastItsEnd,
    /// The same, with the end of its children.
    PastTheEndOfItsChildren,
    /// It doesn't start in its sprint.
    OutsideItsSprint,
    /// Its team works by the week.
    KanbanInSprint,
    /// It starts before this other one is done. When the other one is waiting and only this one is
    /// in the plan, it's the other way around.
    Dependency(u64),
}

pub(super) struct Look<'a> {
    pub plan: &'a Plan,
    pub items: &'a [u64],
    pub index: &'a Index,
    pub names: &'a Names,
    pub spans: &'a HashMap<u64, Span>,
    pub dependencies: &'a Dependencies,
    pub today: NaiveDate,
    pub sprint_days: &'a HashMap<u64, (NaiveDate, NaiveDate)>,
}

pub(super) fn warnings(look: &Look) -> Vec<(u64, Warning)> {
    let Look {
        plan,
        index,
        names,
        spans,
        sprint_days,
        ..
    } = look;
    let end_field = &plan.dates.rules(names).end;
    let day = |side: Option<(NaiveDate, From)>| side.map(|it| it.0);
    let sprint_field = names.sprint_field();
    let team_field = names.field_of_type("atlassian-team");
    let mut found = Vec::new();
    for id in look.items {
        let (Some(item), Some(span)) = (index.item(*id), spans.get(id)) else {
            continue;
        };
        let mut warn = |is_wrong: bool, warning| {
            if is_wrong {
                found.push((*id, warning));
            }
        };
        let (start, end) = (day(span.start), day(span.end));
        let both = |a: Option<NaiveDate>, b: Option<NaiveDate>| a.zip(b);
        if let Some(parent) = item.parent().and_then(|parent| spans.get(&parent)) {
            let starts = both(start, day(parent.start));
            warn(
                starts.is_some_and(|(it, parent)| it < parent),
                Warning::StartsBeforeParent,
            );
            let ends = both(end, day(parent.end));
            warn(
                ends.is_some_and(|(it, parent)| it > parent),
                Warning::EndsAfterParent,
            );
        }
        if end_field != "duedate"
            && let (Some(end), Some(Fact::Date(due))) = (end, item.get("duedate"))
        {
            warn(end > *due, Warning::EndsAfterDueDate);
        }
        let status = item.first("status");
        if status.is_some_and(|status| names.is_done(&status.id)) {
            continue;
        }
        if let Some((end, from)) = span.end {
            let warning = match from {
                From::Children => Warning::PastTheEndOfItsChildren,
                _ => Warning::PastItsEnd,
            };
            warn(end < look.today, warning);
        }
        let sprints_of = sprint_field.map_or(&[][..], |field| item.items(field));
        if let Some(sprint) = open_of(sprints_of, names) {
            let id = sprint.id.parse().ok();
            let days = id.and_then(|id: u64| sprint_days.get(&id));
            let is_outside = days.zip(start);
            let is_outside = is_outside.is_some_and(|((a, b), it)| !(*a..=*b).contains(&it));
            warn(is_outside, Warning::OutsideItsSprint);
            let team = team_of(item, plan, team_field);
            let team = plan.teams.iter().find(|it| Some(&*it.id) == team);
            let by_week = team.is_some_and(|team| team.style == Style::Weeks);
            warn(by_week, Warning::KanbanInSprint);
        }
    }
    let late = |it: &&crate::timeline::Dependency| it.late;
    let inside = look.dependencies.inside.iter().filter(late);
    found.extend(inside.map(|it| (it.to, Warning::Dependency(it.from))));
    let here: std::collections::HashSet<u64> = look.items.iter().copied().collect();
    for it in look.dependencies.outside.iter().filter(late) {
        found.push(match here.contains(&it.to) {
            true => (it.to, Warning::Dependency(it.from)),
            false => (it.from, Warning::Dependency(it.to)),
        });
    }
    found
}
