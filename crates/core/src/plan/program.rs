//! A program board: teams as rows, and periods of a few weeks as columns. The rules are under task 6
//! of `docs/superpowers/plans/2026-12-24-32-plans.md`.

use std::collections::{BTreeMap, HashMap};

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Opened, Plan, PlanChange, PlanTeam, Style,
    capacity::{ALMOST, Work, loads, open_of, periods},
};
use crate::{
    facts::Facts,
    jql::Names,
    spans::{DateRules, Dates, From},
    timeline::{By, Dependency, DragFrom, clear, into_sprint},
};

/// How many weeks a board can cover, as in Jira.
const WEEKS: std::ops::RangeInclusive<u16> = 7..=16;
/// How long before a board work can start and still count right.
const EARLIER: Days = Days::new(366);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramBoard {
    pub name: String,
    pub start: NaiveDate,
    /// How long each column is.
    pub weeks: u8,
    pub columns: u8,
    /// The id of a field and that of a value in it. Other work isn't on the board.
    pub only: Option<(String, String)>,
    /// The ids of the sprints in each column, by the id of the team.
    pub sprints: BTreeMap<String, Vec<Vec<u64>>>,
}

/// What is where. Every list goes by rank.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placed {
    /// Also what ends outside the board.
    pub unplanned: Vec<u64>,
    /// Per team of the plan, the work in each column. The last lane has the work without one of
    /// those teams.
    pub lanes: Vec<(Option<String>, Vec<Vec<u64>>)>,
}

/// How full a column of a team is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    /// Without what is done.
    pub planned: f64,
    pub capacity: f64,
}

impl ProgramBoard {
    /// Six columns of two weeks, as Jira starts one.
    pub fn new(name: String, start: NaiveDate) -> ProgramBoard {
        ProgramBoard {
            name,
            start,
            weeks: 2,
            columns: 6,
            only: None,
            sprints: BTreeMap::new(),
        }
    }

    /// What is wrong with its length, for people.
    pub fn trouble(&self) -> Option<String> {
        let weeks = u16::from(self.weeks) * u16::from(self.columns);
        let last = Days::new(u64::from(weeks) * 7);
        if !WEEKS.contains(&weeks) {
            let weeks = match weeks {
                1 => "1 week".into(),
                weeks => format!("{weeks} weeks"),
            };
            return Some(format!(
                "A program board covers 7 to 16 weeks, and this is {weeks}"
            ));
        }
        let ends = self.start.checked_add_days(last);
        ends.is_none().then(|| "Choose an earlier start".into())
    }

    /// The first and last day of each column.
    pub fn days(&self) -> Vec<(NaiveDate, NaiveDate)> {
        let length = u64::from(self.weeks) * 7;
        let day = |days: u64| self.start.checked_add_days(Days::new(days));
        let column = |at: u64| Some((day(at * length)?, day(((at + 1) * length).checked_sub(1)?)?));
        (0..u64::from(self.columns)).map_while(column).collect()
    }

    /// Whether its last day has passed.
    pub fn is_finished(&self, today: NaiveDate) -> bool {
        self.days().last().is_some_and(|(_, last)| *last < today)
    }

    /// The sprints of a team in one column.
    fn linked(&self, team: &str, column: usize) -> &[u64] {
        let sprints = self.sprints.get(team).and_then(|all| all.get(column));
        sprints.map(Vec::as_slice).unwrap_or_default()
    }

    /// The column that has this sprint of a team.
    fn column_of(&self, team: &str, sprint: u64) -> Option<usize> {
        let columns = self.sprints.get(team)?.iter();
        let mut columns = columns.take(self.columns.into());
        columns.position(|sprints| sprints.contains(&sprint))
    }
}

/// Where each work item is on a board.
pub fn placed(board: &ProgramBoard, plan: &Plan, opened: &Opened, names: &Names) -> Placed {
    let rules = plan.dates.rules(names);
    let look = Look::new(board, plan, opened, names, &rules);
    let columns = usize::from(board.columns);
    let teams = plan.teams.iter().map(|team| Some(team.id.clone()));
    let lanes = teams.chain([None]);
    let mut placed = Placed {
        unplanned: Vec::new(),
        lanes: lanes
            .map(|team| (team, vec![Vec::new(); columns]))
            .collect(),
    };
    // They are in order of rank already.
    for (id, work) in opened.items.iter().zip(&opened.work) {
        let Some(item) = look.shows(*id, work) else {
            continue;
        };
        let team = look.team_of(work);
        let column = look.column(item, work, team);
        match column {
            Some(column) => {
                let lane = team.and_then(|it| plan.teams.iter().position(|team| team.id == it.id));
                placed.lanes[lane.unwrap_or(plan.teams.len())].1[column].push(*id);
            }
            None => placed.unplanned.push(*id),
        }
    }
    placed
}

impl Placed {
    /// The lane and column of a work item.
    pub fn place(&self, item: u64) -> Option<(usize, usize)> {
        self.lanes
            .iter()
            .enumerate()
            .find_map(|(lane, (_, cells))| {
                let column = cells.iter().position(|ids| ids.contains(&item))?;
                Some((lane, column))
            })
    }

    /// The dependencies of a plan, late as this board shows them: in one column they are, unless
    /// blocked work may be in the same period.
    pub fn dependencies(&self, plan: &Plan, opened: &Opened) -> Vec<Dependency> {
        let mut columns: HashMap<u64, usize> = HashMap::new();
        for (_, cells) in &self.lanes {
            let cells = cells.iter().enumerate();
            columns.extend(cells.flat_map(|(at, ids)| ids.iter().map(move |id| (*id, at))));
        }
        let all = &opened.dependencies;
        let all = all.inside.iter().chain(&all.outside).cloned();
        let all = all.map(|mut it| {
            if let (true, Some(from), Some(to)) =
                (it.arrow, columns.get(&it.from), columns.get(&it.to))
            {
                it.late = match from.cmp(to) {
                    std::cmp::Ordering::Less => it.late,
                    std::cmp::Ordering::Equal => !plan.same_period,
                    std::cmp::Ordering::Greater => true,
                };
            }
            it
        });
        let mut all: Vec<Dependency> = all.collect();
        // The work items come in any order, and a list on screen shouldn't.
        all.sort_by_key(|it| (it.from, it.to));
        all
    }
}

/// How full each column of a team is. `None` for one without sprints.
pub fn rooms(
    board: &ProgramBoard,
    plan: &Plan,
    opened: &Opened,
    names: &Names,
    team: &str,
) -> Vec<Option<Room>> {
    let team = plan.teams.iter().find(|it| it.id == team);
    let sprints = team.map(|team| Sprints::new(board, team, plan, opened, names));
    let column = |at: usize| {
        let sprints = sprints.as_ref()?;
        let linked = board.linked(&sprints.team.id, at).iter();
        let linked = linked.filter_map(|id| sprints.rooms.get(id));
        linked.copied().reduce(|a, b| Room {
            planned: a.planned + b.planned,
            capacity: a.capacity + b.capacity,
        })
    };
    (0..board.columns.into()).map(column).collect()
}

/// Puts a work item in a column of a team, or back to unplanned without one. A team that isn't one
/// of the plan is none.
pub fn put(
    board: &ProgramBoard,
    plan: &Plan,
    opened: &Opened,
    names: &Names,
    item: u64,
    team: Option<&str>,
    column: Option<usize>,
) -> PlanChange {
    let rules = plan.dates.rules(names);
    let look = Look::new(board, plan, opened, names, &rules);
    let mut change = PlanChange::default();
    let places = opened.items.iter().position(|id| *id == item);
    let Some((item, work)) = places.and_then(|at| {
        let work = &opened.work[at];
        Some((look.shows(item, work)?, work))
    }) else {
        return change;
    };
    let team = team.and_then(|id| plan.teams.iter().find(|it| it.id == id));
    let was = look.team_of(work);
    let is_other_team = was.map(|it| &it.id) != team.map(|it| &it.id);
    if is_other_team {
        look.give(item, team, &mut change);
    }
    // With only another team it can be in the right column already.
    let now = look.column(item, work, team);
    // It would stay behind in a sprint of the team it leaves.
    let is_left = was.is_some_and(|_| work.level == 0)
        && is_other_team
        && look.linked_column(item, was).is_some()
        && look.linked_column(item, team).is_none();
    let rooms = || {
        let mut rooms = Sprints::new(board, team?, plan, opened, names);
        rooms.leave(item.id);
        Some(rooms)
    };
    match column.filter(|at| *at < board.columns.into()) {
        Some(column) if now != Some(column) || is_left => {
            look.go(item, work, column, rooms().as_mut(), &mut change);
        }
        Some(column) if is_other_team && work.level == 0 => {
            let is_in = look.linked_column(item, team) == Some(column);
            if let Some(mut rooms) = rooms().filter(|_| !is_in) {
                look.put_in_sprint(item, work, column, &mut rooms, &mut change);
            }
        }
        // Unplanned work can come on the board by its new team, and that is fine.
        None if now.is_some() && look.column(item, work, was).is_some() => {
            look.unplan(item, work, team, &mut change)
        }
        _ => {}
    }
    change
}

/// Puts sprints of a team in the columns, and work that is there already in those sprints. Work in
/// another open sprint stays in it.
pub fn add_sprints(
    board: &ProgramBoard,
    plan: &Plan,
    opened: &Opened,
    names: &Names,
    team: &str,
    sprints: Vec<Vec<u64>>,
) -> (ProgramBoard, PlanChange) {
    let mut board = board.clone();
    board.sprints.remove(team);
    if sprints.iter().any(|column| !column.is_empty()) {
        board.sprints.insert(team.into(), sprints);
    }
    let mut change = PlanChange::default();
    let Some(team) = plan.teams.iter().find(|it| it.id == team) else {
        return (board, change);
    };
    let rules = plan.dates.rules(names);
    let look = Look::new(&board, plan, opened, names, &rules);
    let mut rooms = Sprints::new(&board, team, plan, opened, names);
    // By rank, so what comes first gets the room.
    let all = opened.items.iter().zip(&opened.work);
    let moves = all.filter_map(|(id, work)| {
        let item = look.shows(*id, work).filter(|_| work.level == 0)?;
        let is_its = look.team_of(work).is_some_and(|it| it.id == team.id);
        let is_free = look.sprint(item).is_none();
        let its_column = || look.column(item, work, Some(team));
        let column = (is_its && is_free).then(its_column)??;
        let has_sprints = !board.linked(&team.id, column).is_empty();
        has_sprints.then_some((item, work, column))
    });
    let moves: Vec<_> = moves.collect();
    moves.iter().for_each(|(item, ..)| rooms.leave(item.id));
    for (item, work, column) in moves {
        look.put_in_sprint(item, work, column, &mut rooms, &mut change);
    }
    (board, change)
}

/// The sprints of a team that are on a board, and how full they are.
struct Sprints<'a> {
    team: &'a PlanTeam,
    rooms: HashMap<u64, Room>,
    /// How much of each work item is in which of them.
    parts: HashMap<u64, Vec<(u64, f64)>>,
}

impl<'a> Sprints<'a> {
    fn new(
        board: &ProgramBoard,
        team: &'a PlanTeam,
        plan: &Plan,
        opened: &Opened,
        names: &Names,
    ) -> Sprints<'a> {
        let mut sprints = Sprints {
            team,
            rooms: HashMap::new(),
            parts: HashMap::new(),
        };
        let days = board.days();
        let linked: Vec<u64> = match (board.sprints.get(&team.id), team.style) {
            (Some(all), Style::Sprints) => all.iter().flatten().copied().collect(),
            _ => return sprints,
        };
        let (Some((first, _)), Some((_, last))) = (days.first(), days.last()) else {
            return sprints;
        };
        // A sprint can be in a column that it isn't in by its dates.
        let theirs = linked.iter().filter_map(|id| opened.sprint_days.get(id));
        let (first, last) = theirs.fold((*first, *last), |(first, last), (start, end)| {
            (first.min(*start), last.max(*end))
        });
        // Those without dates follow one after the other on the last of the team.
        let is_undated = |id: &u64| !opened.sprint_days.contains_key(id);
        let last = match linked.iter().any(is_undated) {
            true => {
                let undated = names.sprints().into_iter();
                let undated = undated.filter(|(it, closed)| !closed && is_undated(&it.id));
                let days = undated.count() as u64 * u64::from(team.weeks.max(1)) * 7;
                let latest = opened.sprint_days.values().map(|it| it.1).max();
                let latest = latest.unwrap_or(last).max(last).max(opened.today);
                latest.checked_add_days(Days::new(days)).unwrap_or(latest)
            }
            false => last,
        };
        // Work that starts before the first period would count there.
        let first = first.checked_sub_days(EARLIER).unwrap_or(first);
        let all = periods(team, plan.estimate, (first, last), names, opened.today);
        for (period, load) in all.iter().zip(loads(team, &all, opened)) {
            if let Some(id) = period.sprint().filter(|id| linked.contains(id)) {
                let room = Room {
                    planned: load.planned,
                    capacity: period.capacity,
                };
                sprints.rooms.insert(id, room);
                for (item, part) in load.items {
                    sprints.parts.entry(item).or_default().push((id, part));
                }
            }
        }
        sprints
    }

    /// Takes a work item out that gets another place. By its dates it can count in one of these
    /// already, and then it would be in its own way.
    fn leave(&mut self, item: u64) {
        for (sprint, part) in self.parts.remove(&item).unwrap_or_default() {
            if let Some(room) = self.rooms.get_mut(&sprint) {
                room.planned -= part;
            }
        }
    }

    /// The first open sprint of a column with room for this much, or else the first one.
    fn choose(&self, open: &[u64], estimate: f64) -> Option<u64> {
        let fits = |id: &&u64| {
            let room = self.rooms.get(id);
            room.is_some_and(|it| it.planned + estimate <= it.capacity + ALMOST)
        };
        open.iter().find(fits).or(open.first()).copied()
    }
}

/// What it takes to say where a work item is, and to put it elsewhere.
struct Look<'a> {
    board: &'a ProgramBoard,
    plan: &'a Plan,
    opened: &'a Opened,
    names: &'a Names,
    rules: &'a DateRules,
    dates: Dates<'a>,
    days: Vec<(NaiveDate, NaiveDate)>,
    team_field: Option<&'a str>,
}

impl<'a> Look<'a> {
    fn new(
        board: &'a ProgramBoard,
        plan: &'a Plan,
        opened: &'a Opened,
        names: &'a Names,
        rules: &'a DateRules,
    ) -> Look<'a> {
        Look {
            board,
            plan,
            opened,
            names,
            rules,
            dates: Dates::new(rules, names, names.zone()),
            days: board.days(),
            team_field: names.field_of_type("atlassian-team"),
        }
    }

    /// Epics and stories that aren't done. Not what is in the plan only for something below it.
    fn shows(&self, id: u64, work: &Work) -> Option<&'a Facts> {
        let is_kind = (0..=1).contains(&work.level) && !work.is_done;
        let item = self.opened.index.item(id)?;
        let is_chosen = self.board.only.as_ref().is_none_or(|(field, value)| {
            let has = |it: &crate::facts::Named| *it.id == **value;
            item.items(field).iter().any(has)
        });
        (is_kind && is_chosen && !self.opened.outside.contains_key(&id)).then_some(item)
    }

    fn team_of(&self, work: &Work) -> Option<&'a PlanTeam> {
        let team = work.team.as_deref()?;
        self.plan.teams.iter().find(|it| it.id == team)
    }

    /// The open one it is in.
    fn sprint(&self, item: &Facts) -> Option<u64> {
        let its = item.items(self.names.sprint_field()?);
        open_of(its, self.names)?.id.parse().ok()
    }

    /// The column that has the sprint of a work item for this team.
    fn linked_column(&self, item: &Facts, team: Option<&PlanTeam>) -> Option<usize> {
        self.board.column_of(&team?.id, self.sprint(item)?)
    }

    /// The column of a work item with this team: that of its sprint, or else of its last day. Not by
    /// its children, because then nobody could take it off the board.
    fn column(&self, item: &Facts, work: &Work, team: Option<&PlanTeam>) -> Option<usize> {
        let linked = self.linked_column(item, team.filter(|_| work.level == 0));
        linked.or_else(|| {
            let sprints = item.items(self.names.sprint_field().unwrap_or_default());
            let (end, _) = self.dates.alone(item, sprints).end?;
            let mut days = self.days.iter();
            days.position(|(first, last)| (*first..=*last).contains(&end))
        })
    }

    fn drag<'b>(&'b self, none: &'b HashMap<u64, (NaiveDate, NaiveDate)>) -> DragFrom<'b> {
        DragFrom {
            spans: &self.opened.spans,
            rules: self.rules,
            index: &self.opened.index,
            names: self.names,
            sprints: none,
            by: By::Dates,
        }
    }

    /// Gives a work item another team, or none.
    fn give(&self, item: &Facts, team: Option<&PlanTeam>, change: &mut PlanChange) {
        let (none, id) = (HashMap::new(), item.id);
        let of_plan = &self.plan.scenario().teams;
        let field = self.team_field;
        let its = field.and_then(|field| item.first(field));
        let is_ours = |team: &&PlanTeam| team.id.starts_with("plan:") || field.is_none();
        if let Some(team) = team.filter(is_ours) {
            return change.teams.push((id, Some(team.id.clone())));
        }
        if of_plan.contains_key(&id) {
            change.teams.push((id, None));
        }
        let value = |id: &str, name: &str| json!({"id": id, "name": name});
        let from = its.map_or(Value::Null, |it| value(&it.id, &it.name));
        let to = team.map_or(Value::Null, |it| value(&it.id, &it.name));
        if let Some(field) = field.filter(|_| from["id"] != to["id"]) {
            let step = self.drag(&none).step(item, field, from, to);
            change.steps.push(step);
        }
    }

    /// Puts a work item in a column: in a sprint of its team there, or else on its days. An epic
    /// only ends there.
    fn go(
        &self,
        item: &Facts,
        work: &Work,
        column: usize,
        sprints: Option<&mut Sprints>,
        change: &mut PlanChange,
    ) {
        let Some((first, last)) = self.days.get(column).copied() else {
            return;
        };
        let none = HashMap::new();
        let drag = self.drag(&none);
        if work.level > 0 {
            let end = drag.to_day(item, &self.rules.end, last);
            return change.steps.extend(end);
        }
        let team = sprints.as_ref().map(|it| it.team);
        if let Some(sprints) = sprints
            && self.put_in_sprint(item, work, column, sprints, change)
        {
            return;
        }
        // It would stay in the column of its sprint, or get a warning that it is outside it.
        let its = self.sprint(item);
        let is_in = its.is_some_and(|sprint| {
            let days = self.opened.sprint_days.get(&sprint);
            team.is_none_or(|it| it.style == Style::Sprints)
                && days.is_some_and(|(start, end)| (*start..=*end).contains(&first))
                && self.linked_column(item, team).is_none()
                && self.linked_column(item, self.team_of(work)).is_none()
        });
        if !is_in {
            change.steps.extend(into_sprint(item.id, None, &drag));
        }
        change
            .steps
            .extend(drag.to_day(item, &self.rules.start, first));
        change
            .steps
            .extend(drag.to_day(item, &self.rules.end, last));
    }

    /// `false` when the team has no open sprint in this column.
    fn put_in_sprint(
        &self,
        item: &Facts,
        work: &Work,
        column: usize,
        sprints: &mut Sprints,
        change: &mut PlanChange,
    ) -> bool {
        let linked = self.board.linked(&sprints.team.id, column).iter().copied();
        let is_open = |id: &u64| self.names.is_closed(&id.to_string()) == Some(false);
        let open: Vec<u64> = linked
            .filter(|_| sprints.team.style == Style::Sprints)
            .filter(is_open)
            .collect();
        let estimate = work.estimate.unwrap_or_default();
        let Some(sprint) = sprints.choose(&open, estimate) else {
            return false;
        };
        if let Some(room) = sprints.rooms.get_mut(&sprint) {
            room.planned += estimate;
        }
        let none = HashMap::new();
        let drag = self.drag(&none);
        change
            .steps
            .extend(into_sprint(item.id, Some(sprint), &drag));
        let Some((first, last)) = self.opened.sprint_days.get(&sprint).copied() else {
            return true;
        };
        // Dates of its own count before those of the sprint, on the timeline and in Jira.
        let own = self.dates.alone(item, &[]);
        let sides = [
            (&self.rules.start, own.start, first),
            (&self.rules.end, own.end, last),
        ];
        for (field, side, to) in sides {
            let is_outside = |(day, from)| from == From::Own && !(first..=last).contains(&day);
            if side.is_some_and(is_outside) {
                change.steps.extend(drag.to_day(item, field, to));
            }
        }
        true
    }

    /// Takes away the sprint or the dates, whichever keeps it on the board, or both.
    fn unplan(&self, item: &Facts, work: &Work, team: Option<&PlanTeam>, change: &mut PlanChange) {
        let none = HashMap::new();
        let drag = self.drag(&none);
        let sprint_field = self.names.sprint_field().unwrap_or_default();
        let is_story = work.level == 0;
        let dates = [
            is_story.then_some(&*self.rules.start),
            Some(&*self.rules.end),
        ];
        for (sprint_goes, dates_go) in [(true, false), (false, true), (true, true)] {
            let sprint = into_sprint(item.id, None, &drag).filter(|_| sprint_goes && is_story);
            let mut without: Vec<&str> = Vec::new();
            if sprint.is_some() {
                without.push(sprint_field);
            }
            if dates_go {
                without.extend(dates.iter().flatten());
            }
            let mut looks = item.clone();
            let fields = item.fields.iter();
            let fields = fields.filter(|(field, _)| !without.contains(&&**field));
            looks.fields = fields.cloned().collect();
            if self.column(&looks, work, team).is_none() {
                change.steps.extend(sprint);
                if dates_go {
                    change.steps.extend(clear(item.id, is_story, true, &drag));
                }
                return;
            }
        }
    }
}
