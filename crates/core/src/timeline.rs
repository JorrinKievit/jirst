//! Bars on a timeline, the dependencies between them, and what a drag changes.

use std::{
    collections::{BTreeMap, HashMap, HashSet, hash_map::Entry},
    sync::Arc,
};

use chrono::{DateTime, Months, NaiveDate, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    board::{CardColour, Sprint},
    edits::{Change, LinkEnd, OWN, Step},
    facts::{Fact, Facts, Index, Named},
    jql::{Kind, Names},
    query::Basic,
    rows::{Column, RowsView},
    spans::{DateRules, From, Grip, Span, SprintOrder},
    sprints::on_the_clock,
};

#[cfg(test)]
mod tests;

/// The level of an epic.
const EPICS: u8 = 1;

/// How someone wants to see a timeline.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineView {
    pub rows: RowsView,
    pub zoom: Zoom,
    pub columns: Vec<Column>,
    /// For work items at level 0. A board with sprints starts with [`By::Sprints`].
    pub by: By,
    pub done_parents: DoneParents,
    /// The highest level that shows. `None` is that of epics.
    pub top_level: Option<u8>,
    pub sprints: bool,
    pub versions: bool,
    pub links: LinksAs,
    /// Whether a badge says how many links it stands for.
    pub counts: bool,
    /// The ids of the types of links to show. `None` is only the one called "Blocks".
    pub link_types: Option<Vec<String>>,
    pub progress: bool,
    pub colour: BarColour,
    pub filter: Basic,
}

impl Default for TimelineView {
    fn default() -> TimelineView {
        TimelineView {
            rows: RowsView::default(),
            zoom: Zoom::Months,
            columns: vec![Column {
                field: "status".into(),
                width: None,
            }],
            by: By::Dates,
            done_parents: DoneParents::Always,
            top_level: None,
            sprints: true,
            versions: true,
            links: LinksAs::Lines,
            counts: true,
            link_types: None,
            progress: true,
            colour: BarColour::Own,
            filter: Basic::default(),
        }
    }
}

impl TimelineView {
    /// The ids of the types of links to show.
    pub fn kinds(&self, names: &Names) -> Vec<String> {
        if let Some(kinds) = &self.link_types {
            return kinds.clone();
        }
        let blocks = names.link_types().filter(|(_, it)| it["name"] == "Blocks");
        blocks.map(|(id, _)| id.into()).collect()
    }

    /// The type of a link that someone draws: "Blocks", or else the first one that shows. `None`
    /// when none shows, or when the site has links turned off.
    pub fn new_link<'n>(&self, names: &'n Names) -> Option<&'n Value> {
        let kinds = self.kinds(names);
        let shown = names
            .link_types()
            .filter(|(id, _)| kinds.iter().any(|it| it == id));
        let (_, kind) = shown.min_by_key(|(id, _)| !names.is_blocks(id))?;
        Some(kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zoom {
    Weeks,
    Months,
    Quarters,
    Years,
    /// The first and last day. It fills the width.
    Range(NaiveDate, NaiveDate),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinksAs {
    Lines,
    Badges,
    Off,
}

/// What a work item follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum By {
    Sprints,
    Dates,
}

/// How long finished parents show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DoneParents {
    Always,
    Months(u8),
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarColour {
    Status,
    /// What Jira has in "Issue color", else purple.
    Own,
    /// The id of a field, and a colour for the id of each value.
    Field(String, BTreeMap<String, CardColour>),
}

/// The work items of a timeline.
#[derive(Debug, PartialEq, Eq)]
pub struct Work {
    pub items: Vec<u64>,
    /// There is nothing at the highest level, and something has a parent. So the filter of the
    /// board may leave the parents out.
    pub no_parents: bool,
    /// Those that aren't in `items` because they have no parent.
    pub parentless: Vec<u64>,
}

/// The work items to show, before any filter. `scope` is everything on the board or in the space,
/// and `business` means that it is a business space, which shows every level.
pub fn work(
    scope: &[u64],
    view: &TimelineView,
    business: bool,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
) -> Work {
    let mut places = HashMap::with_capacity(scope.len());
    let mut all = Vec::with_capacity(scope.len());
    let fields = ["issuetype", "parent"].map(|field| index.shared(field));
    let levels = names.levels();
    for item in scope.iter().filter_map(|id| index.item(*id)) {
        let Entry::Vacant(place) = places.entry(item.id) else {
            continue;
        };
        place.insert(all.len());
        let [kind, parent] = item.look_up(&fields).map(first);
        let level = kind.and_then(|kind| levels.get(&*kind.id)).copied();
        let parent = parent.map(|it| it.id.parse::<u64>().ok());
        all.push((item, level.unwrap_or_default(), parent));
    }

    // A board shows two levels, and a business space and a flat list all of them.
    let two_levels = view.rows.nested && !business;
    let top = i64::from(view.top_level.unwrap_or(EPICS));
    let (mut parentless, mut has_top, mut has_child) = (Vec::new(), false, false);
    let mut shows = vec![true; all.len()];
    if two_levels {
        for ((item, level, parent), shows) in all.iter().zip(&mut shows) {
            let is_below = *level == top - 1;
            *shows = *level == top || is_below && parent.is_some();
            has_top |= *level == top;
            has_child |= is_below && parent.is_some();
            parentless.extend((is_below && parent.is_none()).then_some(item.id));
        }
    }

    if view.rows.nested && view.done_parents != DoneParents::Always {
        let place = |id: &u64| places.get(id).copied().filter(|at| shows[*at]);
        let is_parent = |(at, (item, level, parent)): (usize, &(&Facts, i64, Option<_>))| {
            let is_top = shows[at] && parent.flatten().and_then(|id| place(&id)).is_none();
            let is_parent = match two_levels {
                true => *level == top,
                false => *level > 0 || index.children(item.id).iter().any(|id| place(id).is_some()),
            };
            is_top && is_parent && is_over(item, view.done_parents, names, now)
        };
        let over = all.iter().enumerate().filter(|it| is_parent(*it));
        let mut next: Vec<u64> = over.map(|(_, (item, ..))| item.id).collect();
        // Everything below them goes too.
        while let Some(id) = next.pop() {
            if let Some(at) = places.get(&id).filter(|at| shows[**at]) {
                shows[*at] = false;
                next.extend(index.children(id));
            }
        }
    }
    let shown = all.iter().zip(&shows).filter(|(_, shows)| **shows);
    Work {
        items: shown.map(|((item, ..), _)| item.id).collect(),
        no_parents: has_child && !has_top,
        parentless,
    }
}

/// Whether this parent is finished, for longer than people want to see it.
fn is_over(item: &Facts, show: DoneParents, names: &Names, now: DateTime<Utc>) -> bool {
    let is_done = || {
        let status = item.first("status");
        status.is_some_and(|status| names.is_done(&status.id))
    };
    match show {
        DoneParents::Always => false,
        DoneParents::Never => is_done(),
        DoneParents::Months(months) => {
            let Some(Fact::Time(since)) = item.get("statuscategorychangedate") else {
                return false;
            };
            let until = since.checked_add_months(Months::new(months.into()));
            until.is_some_and(|until| until < now) && is_done()
        }
    }
}

fn first(fact: Option<&Fact>) -> Option<&Named> {
    match fact? {
        Fact::Items(items) => items.first(),
        _ => None,
    }
}

/// A link between two work items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub link: Arc<str>,
    /// The id of its type.
    pub kind: Arc<str>,
    /// This one has to be done first.
    pub from: u64,
    pub to: u64,
    pub late: bool,
    /// Not for a type with one name for both sides. That one is never late.
    pub arrow: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dependencies {
    /// Both ends are here.
    pub inside: Vec<Dependency>,
    /// One end is somewhere else, and maybe not in the local copy.
    pub outside: Vec<Dependency>,
}

/// The other ends of links that aren't in `items`. Give [`spans`](crate::spans::spans) these too.
pub fn linked(items: &[u64], kinds: &[String], index: &Index) -> Vec<u64> {
    let mut seen: HashSet<u64> = items.iter().copied().collect();
    let links = items.iter().filter_map(|id| index.item(*id));
    let links = links.flat_map(Facts::links);
    let shown = links.filter(|link| kinds.iter().any(|kind| **kind == *link.kind));
    let others = shown.map(|link| link.other);
    others.filter(|other| seen.insert(*other)).collect()
}

/// The links of these types, each one once. With `same_sprint`, two work items in one sprint are
/// never late.
pub fn dependencies(
    items: &[u64],
    kinds: &[String],
    spans: &HashMap<u64, Span>,
    same_sprint: bool,
    index: &Index,
    names: &Names,
) -> Dependencies {
    let here: HashSet<u64> = items.iter().copied().collect();
    // The two sides of a link have different names when it has a direction.
    let arrows = names
        .link_types()
        .filter(|(_, it)| it["inward"] != it["outward"]);
    let arrows: HashSet<&str> = arrows.map(|(id, _)| id).collect();
    let order = SprintOrder::new(names);
    let sprint = |id: u64| {
        let sprints = index.item(id)?.items(names.sprint_field()?);
        order.current(sprints).map(|sprint| &sprint.id)
    };
    let in_one_sprint = |a, b| sprint(a).is_some_and(|it| Some(it) == sprint(b));
    // With the place in `inside` of those that are there.
    let mut seen = HashMap::new();
    let mut found = Dependencies::default();
    for item in items.iter().filter_map(|id| index.item(*id)) {
        for link in item.links() {
            if !kinds.iter().any(|kind| **kind == *link.kind) {
                continue;
            }
            let (from, to) = match link.outward {
                true => (item.id, link.other),
                false => (link.other, item.id),
            };
            // Not by its id: one side can still have the temporary one of a pending edit.
            match seen.entry((&link.kind, from, to)) {
                Entry::Vacant(place) => {
                    place.insert(found.inside.len());
                }
                Entry::Occupied(place) => {
                    let known = found.inside.get_mut(*place.get());
                    if let Some(known) = known.filter(|it| it.link.starts_with(OWN)) {
                        known.link = link.id.clone();
                    }
                    continue;
                }
            }
            let arrow = arrows.contains(&*link.kind);
            let overlaps = || match (spans.get(&from), spans.get(&to)) {
                (Some(from), Some(to)) => is_late(from, to),
                _ => false,
            };
            let late = arrow && overlaps() && !(same_sprint && in_one_sprint(from, to));
            let all = match here.contains(&link.other) {
                true => &mut found.inside,
                false => &mut found.outside,
            };
            all.push(Dependency {
                link: link.id.clone(),
                kind: link.kind.clone(),
                from,
                to,
                late,
                arrow,
            });
        }
    }
    found
}

/// Whether `to` starts before `from` is done. Not when one of those dates isn't known.
pub fn is_late(from: &Span, to: &Span) -> bool {
    match (from.end, to.start) {
        (Some((end, _)), Some((start, _))) => start <= end,
        _ => false,
    }
}

/// What a drag needs to know. `spans` are the ones on screen, so the bar ends up where someone
/// dropped it. What the edits are made from comes from `index`.
#[derive(Clone, Copy)]
pub struct DragFrom<'a> {
    pub spans: &'a HashMap<u64, Span>,
    pub rules: &'a DateRules,
    pub index: &'a Index,
    pub names: &'a Names,
    /// Of the sprints on this board only, from [`sprint_days`](crate::spans::sprint_days). Those of
    /// another board would take work too. Nothing goes to a closed one.
    pub sprints: &'a HashMap<u64, (NaiveDate, NaiveDate)>,
    pub by: By,
}

/// The edits for a bar that moved this many days, or one of its edges. Children that are in `spans`
/// move along with their parent. One that follows a sprint or version stays, with all below it.
pub fn drag(item: u64, grip: Grip, days: i64, from: &DragFrom) -> Vec<Step> {
    let (Some(facts), Some(span)) = (from.index.item(item), from.spans.get(&item)) else {
        return Vec::new();
    };
    let start = span.start.map(|it| it.0);
    let end = span.end.map(|it| it.0);
    let Some(shown) = (match grip {
        Grip::End => end.or(start),
        _ => start.or(end),
    }) else {
        return Vec::new();
    };
    let Some(day) = later(shown, days).filter(|day| *day != shown) else {
        return Vec::new();
    };
    if from.goes_by_sprint(facts) {
        return match grip {
            Grip::Whole => from.to_sprint(facts, day).into_iter().collect(),
            _ => Vec::new(),
        };
    }

    // One edge stops at the other, unless they were the wrong way round already.
    let in_order = start.zip(end).is_none_or(|(start, end)| start <= end);
    let edge = |field: &str, day: NaiveDate| {
        let step = (day != shown).then(|| from.to_day(facts, field, day));
        step.flatten().into_iter().collect()
    };
    match grip {
        Grip::Start => {
            let last = end.filter(|_| in_order).unwrap_or(day);
            return edge(&from.rules.start, day.min(last));
        }
        Grip::End => {
            let first = start.filter(|_| in_order).unwrap_or(day);
            return edge(&from.rules.end, day.max(first));
        }
        Grip::Whole => {}
    }
    let mut steps = Vec::new();
    from.shift(facts, days, |it| it != From::Children, &mut steps);
    let mut seen = HashSet::from([item]);
    let mut next = from.index.children(item).to_vec();
    while let Some(id) = next.pop() {
        if !seen.insert(id) {
            continue;
        }
        let stays = |side: Option<(NaiveDate, From)>| {
            side.is_some_and(|(_, from)| matches!(from, From::Sprint | From::Version))
        };
        let span = from.spans.get(&id);
        if span.is_some_and(|span| stays(span.start) || stays(span.end)) {
            continue;
        }
        if let Some(child) = from.index.item(id) {
            from.shift(child, days, |it| it == From::Own, &mut steps);
        }
        next.extend(from.index.children(id));
    }
    steps
}

/// The open sprint after or before the one that a work item is in, and the edit that brings it there.
/// When it is in none, the first or last.
pub fn next_sprint(item: u64, later: bool, from: &DragFrom) -> Option<(String, Step)> {
    let facts = from.index.item(item)?;
    if from.level(facts) < 0 {
        return None;
    }
    let mut open = from.open_sprints();
    let now = from.sprint_of(facts, &open).map(|it| it.id);
    open.retain(|it| from.sprints.contains_key(&it.id));
    open.sort_by_key(|it| (from.sprints[&it.id], it.id));
    // In one of another board, or without dates, nothing says what comes after it.
    let now = match now {
        Some(now) => Some(open.iter().position(|it| it.id == now)?),
        None => None,
    };
    let to = match (now, later) {
        (Some(at), true) => at + 1,
        (Some(at), false) => at.checked_sub(1)?,
        (None, true) => 0,
        (None, false) => open.len().checked_sub(1)?,
    };
    let to = open.get(to)?;
    Some((to.name.clone(), from.put_in(facts, Some(to))?))
}

/// The edits for a click on the empty line of a work item.
pub fn place(item: u64, on: NaiveDate, zoom: Zoom, from: &DragFrom) -> Vec<Step> {
    let Some(facts) = from.index.item(item) else {
        return Vec::new();
    };
    if from.goes_by_sprint(facts) {
        return from.to_sprint(facts, on).into_iter().collect();
    }
    let days = match zoom {
        Zoom::Weeks => 7,
        Zoom::Months => 14,
        Zoom::Quarters => 30,
        Zoom::Years => 90,
        // About a tenth of what is in view, as in the others.
        Zoom::Range(first, last) => (((last - first).num_days() + 1) / 10).clamp(7, 90),
    };
    let rules = from.rules;
    // Without a field for the start, the bar is a mark on its last day.
    let last = match rules.start.is_empty() {
        true => Some(on),
        false => later(on, days - 1),
    };
    let start = from.to_day(facts, &rules.start, on);
    let end = last.and_then(|last| from.to_day(facts, &rules.end, last));
    start.into_iter().chain(end).collect()
}

/// The edits that take away the start, the end or both of a work item.
pub fn clear(item: u64, start: bool, end: bool, from: &DragFrom) -> Vec<Step> {
    let Some(facts) = from.index.item(item) else {
        return Vec::new();
    };
    let sides = [(start, &from.rules.start), (end, &from.rules.end)];
    let fields = sides.into_iter().filter(|(goes, _)| *goes);
    let steps = fields.filter_map(|(_, field)| {
        let now = match facts.get(field)? {
            Fact::Date(day) => json!(day),
            Fact::Time(at) => written(*at),
            _ => return None,
        };
        Some(from.step(facts, field, now, Value::Null))
    });
    steps.collect()
}

/// The edit that puts a work item in this sprint, or in none. `None` when it is there already.
pub fn into_sprint(item: u64, sprint: Option<u64>, from: &DragFrom) -> Option<Step> {
    let facts = from.index.item(item)?;
    let to = match sprint {
        Some(id) => Some(from.open_sprints().into_iter().find(|it| it.id == id)?),
        None => None,
    };
    from.put_in(facts, to.as_ref())
}

/// The edit that links two work items. The one that ends first blocks the other, and without a
/// difference that is the one someone dragged from. `kind` is as Jira lists it.
pub fn connect(
    from: u64,
    to: u64,
    spans: &HashMap<u64, Span>,
    kind: &Value,
    index: &Index,
) -> Step {
    let end = |id: u64| spans.get(&id).and_then(|span| span.end).map(|it| it.0);
    let (first, second) = match end(from).zip(end(to)) {
        Some((from_ends, to_ends)) if to_ends < from_ends => (to, from),
        _ => (from, to),
    };
    Step {
        item: first,
        change: Change::Link {
            kind: kind.clone(),
            outward: true,
            other: link_end(second, index),
        },
        after: Vec::new(),
    }
}

/// A work item the way `issuelinks` has it.
pub(crate) fn link_end(id: u64, index: &Index) -> LinkEnd {
    let mut shown = json!({"id": id.to_string()});
    if let Some(item) = index.item(id) {
        shown["key"] = json!(item.key);
        if let Some(Fact::Text(summary)) = item.get("summary") {
            shown["fields"]["summary"] = json!(summary);
        }
        for field in ["status", "issuetype"] {
            if let Some(value) = item.first(field) {
                shown["fields"][field] = json!({"id": value.id, "name": value.name});
            }
        }
    }
    LinkEnd { id, shown }
}

/// A moment as Jira writes it.
fn written(at: DateTime<Utc>) -> Value {
    json!(at.format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string())
}

/// A day as a new value of this field, which can have a time as well.
pub fn day_in(field: &str, day: NaiveDate, names: &Names) -> Value {
    match names.kind_of(field) {
        Some(Kind::Time) => written(on_the_clock(day.and_time(NaiveTime::MIN), names.zone())),
        _ => json!(day),
    }
}

fn later(day: NaiveDate, days: i64) -> Option<NaiveDate> {
    day.checked_add_signed(TimeDelta::try_days(days)?)
}

impl DragFrom<'_> {
    /// 1 for an epic, 0 for a story and -1 for a sub-task.
    pub fn level(&self, item: &Facts) -> i64 {
        let kind = item.first("issuetype");
        let level = kind.and_then(|kind| self.names.levels().get(&*kind.id).copied());
        level.unwrap_or_default()
    }

    /// Whether its place on the timeline is that of its sprint.
    pub fn goes_by_sprint(&self, item: &Facts) -> bool {
        self.by == By::Sprints && self.level(item) <= 0
    }

    /// Moves the dates of a bar that come from one of these. The new ones are its own.
    fn shift(&self, item: &Facts, days: i64, moves: impl Fn(From) -> bool, steps: &mut Vec<Step>) {
        let Some(span) = self.spans.get(&item.id) else {
            return;
        };
        for (field, side) in [(&self.rules.start, span.start), (&self.rules.end, span.end)] {
            let day = side.filter(|(_, from)| moves(*from));
            let day = day.and_then(|(day, _)| later(day, days));
            steps.extend(day.and_then(|day| self.to_day(item, field, day)));
        }
    }

    /// `None` when it has this date already, or the site doesn't have the field.
    pub fn to_day(self, item: &Facts, field: &str, day: NaiveDate) -> Option<Step> {
        if field.is_empty() {
            return None;
        }
        let zone = self.names.zone();
        let (from, to) = match item.get(field) {
            Some(Fact::Date(old)) => (json!(old), json!(day)),
            // The time on the clock stays.
            Some(Fact::Time(old)) => {
                let time = old.with_timezone(&zone).time();
                let new = on_the_clock(day.and_time(time), zone);
                (written(*old), written(new))
            }
            Some(_) => return None,
            None => (Value::Null, day_in(field, day, self.names)),
        };
        (from != to).then(|| self.step(item, field, from, to))
    }

    /// The edit that brings a work item to the sprint of this day. `None` when there is none, or
    /// when it is in one of them already.
    fn to_sprint(self, item: &Facts, day: NaiveDate) -> Option<Step> {
        // Jira keeps a sub-task in the sprint of its parent.
        if self.level(item) < 0 {
            return None;
        }
        let open = self.open_sprints();
        let days = |sprint: &Sprint| {
            let days = self.sprints.get(&sprint.id).copied();
            days.filter(|(first, last)| (*first..=*last).contains(&day))
        };
        if self.sprint_of(item, &open).and_then(days).is_some() {
            return None;
        }
        let there = open.iter().filter_map(|it| Some((days(it)?, it)));
        let (_, to) = there.min_by_key(|(days, it)| (*days, it.id))?;
        self.put_in(item, Some(to))
    }

    fn open_sprints(&self) -> Vec<Sprint> {
        let all = self.names.sprints().into_iter();
        let open = all.filter(|(_, is_closed)| !is_closed);
        open.map(|(sprint, _)| sprint).collect()
    }

    /// The one of these that a work item is in.
    fn sprint_of<'a>(&self, item: &Facts, open: &'a [Sprint]) -> Option<&'a Sprint> {
        let now = item.items(self.names.sprint_field()?).iter();
        let mut now =
            now.filter_map(|it| open.iter().find(|sprint| *it.id == sprint.id.to_string()));
        now.next_back()
    }

    fn put_in(&self, item: &Facts, to: Option<&Sprint>) -> Option<Step> {
        let field = self.names.sprint_field()?;
        let open = self.open_sprints();
        let now = self.sprint_of(item, &open);
        if now.map(|it| it.id) == to.map(|it| it.id) {
            return None;
        }
        let value = |it: Option<&Sprint>| it.map_or(Value::Null, Sprint::in_work_item);
        Some(self.step(item, field, value(now), value(to)))
    }

    pub(crate) fn step(&self, item: &Facts, field: &str, from: Value, to: Value) -> Step {
        Step {
            item: item.id,
            change: Change::Field {
                field: field.into(),
                name: self.names.field_name(field).into(),
                from,
                to,
            },
            after: Vec::new(),
        }
    }
}
