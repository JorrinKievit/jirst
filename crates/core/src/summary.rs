//! The numbers of a summary: how the work of a space is going.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
    sync::Arc,
};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;

use crate::{
    facts::{Fact, Facts, Index, Named},
    jql::{Names, NotLocal},
    log::Entry,
    model::RefKind,
    query::{Basic, FieldFilter, Test},
};

/// In place of a field: what was created, updated, due or finished in a period.
pub const DATES: &str = "dates";
/// The fields that a summary can be filtered on, next to [`DATES`].
pub const FILTERS: [&str; 5] = ["assignee", "issuetype", "status", "parent", "priority"];

/// How many days the cards look back or ahead, with today.
const WEEK: u64 = 7;
/// How many days finished work stays in the status overview, with today.
const FINISHED: u64 = 14;
/// How long ago something counts for the related spaces.
const RELATED: TimeDelta = TimeDelta::days(30);

#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    /// Completed, updated, created and due.
    pub cards: [Vec<u64>; 4],
    /// By category, and then in Jira's order.
    pub statuses: Vec<Slice>,
    /// The highest first.
    pub priorities: Vec<Slice>,
    /// The most used first.
    pub work_types: Vec<Slice>,
    /// Open work. The one with the most first, and nobody last.
    pub people: Vec<Slice>,
    /// By rank, with the finished ones last. Not for a business space.
    pub epics: Vec<Progress>,
    /// Only for a business space: the ids of other spaces where its people did something, and how
    /// many work items that was about.
    pub related: Vec<(String, usize)>,
}

/// The work items that have the same thing in a field. `None` is an empty field.
#[derive(PartialEq)]
pub struct Slice {
    pub of: Option<Named>,
    pub items: Vec<u64>,
}

/// Without the name, so Jira content can't end up in a log.
impl std::fmt::Debug for Slice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let id = self.of.as_ref().map(|it| &it.id);
        write!(f, "Slice({id:?} {:?})", self.items)
    }
}

/// How far an epic is, by its direct children.
#[derive(Debug, PartialEq, Eq)]
pub struct Progress {
    pub item: u64,
    /// Those that the filters leave.
    pub children: Vec<u64>,
    pub to_do: usize,
    pub in_progress: usize,
    pub done: usize,
}

/// `items` is everything in one space. `Err` when a filter has something that is gone.
pub fn summary(
    items: &[u64],
    filters: &[FieldFilter],
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
    zone: Tz,
) -> Result<Summary, NotLocal> {
    let fields = Row::fields(index, names);
    let categories: HashMap<&str, usize> = names
        .things(RefKind::Status)
        .map(|(id, _)| (id, names.status_category(id).map_or(0, category)))
        .collect();
    let read = |id: &u64| Some(Row::read(index.item(*id)?, &fields, &categories));
    let all: Vec<Row> = items.iter().filter_map(read).collect();
    let days = Calendar {
        zone,
        today: now.with_timezone(&zone).date_naive(),
        names,
    };
    let dates = filters.iter().find(|it| it.field == DATES);
    let dates = dates.and_then(|it| days.period(&it.test));
    let others = filters.iter().filter(|it| it.field != DATES);
    let basic = Basic {
        fields: others.cloned().collect(),
        ..Basic::default()
    };
    let bound = basic.to_query().bind(names, index, now)?;
    let in_dates = |item: &Row, dates: &RangeInclusive<NaiveDate>| {
        // Something can have changed again after it was finished, so that date counts too.
        let of = [item.created, item.updated, item.due];
        of.into_iter().any(|date| days.is_in(date, dates))
            || days.finished(item).is_some_and(|day| dates.contains(&day))
    };
    let passes = |item: &Row| {
        bound.matches(item.facts) && dates.as_ref().is_none_or(|dates| in_dates(item, dates))
    };
    let shown: Vec<&Row> = all.iter().filter(|it| passes(it)).collect();

    let last = |count| days.today - Days::new(count - 1)..=days.today;
    let past = dates.clone().unwrap_or_else(|| last(WEEK));
    let ahead = days.today..=days.today + Days::new(WEEK - 1);
    let ahead = dates.clone().unwrap_or(ahead);
    let ids = |is: &dyn Fn(&Row) -> bool| -> Vec<u64> {
        let items = shown.iter().filter(|it| is(it));
        items.map(|it| it.facts.id).collect()
    };
    let cards = [
        ids(&|it| days.finished(it).is_some_and(|day| past.contains(&day))),
        ids(&|it| days.is_in(it.updated, &past)),
        ids(&|it| days.is_in(it.created, &past)),
        ids(&|it| !it.is_done() && days.is_in(it.due, &ahead)),
    ];

    // Someone who chose dates wants what was finished then.
    let recent = last(FINISHED);
    let is_recent = |item: &Row| {
        let is_new = |day: NaiveDate| recent.contains(&day);
        dates.is_some() || !item.is_done() || days.finished(item).is_some_and(is_new)
    };
    let mut statuses = slices(shown.iter().filter(|it| is_recent(it)), |it| it.status);
    statuses.sort_by_cached_key(|it| {
        let id = it.of.as_ref().map_or("", |it| &it.id);
        let place = names.things(RefKind::Status).position(|(it, _)| it == id);
        let category = names.status_category(id).map_or(0, category);
        (category, place.unwrap_or(usize::MAX), it.name())
    });
    let mut priorities = slices(shown.iter(), |it| it.priority);
    priorities.sort_by_cached_key(|it| {
        let place = it.of.as_ref().map(|it| names.priority_place(&it.id));
        let place = place.map(|place| place.unwrap_or(usize::MAX));
        (place.is_none(), place, it.name())
    });
    let most_first = |it: &Slice| (it.of.is_none(), Reverse(it.items.len()), it.name());
    let mut work_types = slices(shown.iter(), |it| it.work_type);
    work_types.sort_by_cached_key(most_first);
    let mut people = slices(shown.iter().filter(|it| !it.is_done()), |it| it.assignee);
    people.sort_by_cached_key(most_first);

    let space = all.first().and_then(|it| it.facts.first("project"));
    let json = space.and_then(|it| Some(names.thing(RefKind::Space, &it.id)?.1));
    let is_business = json.is_some_and(|it| it["projectTypeKey"] == "business");
    let has_filter = filters.iter().any(|it| !it.test.is_empty());
    let progress = |epic: &&Row| {
        // They can be in another space.
        let children = index.children(epic.facts.id).iter().filter_map(read);
        let children: Vec<Row> = children.filter(|it| passes(it)).collect();
        if children.is_empty() && has_filter && !passes(epic) {
            return None;
        }
        let mut counts = [0; 3];
        for child in &children {
            counts[child.category] += 1;
        }
        let [to_do, in_progress, done] = counts;
        Some(Progress {
            item: epic.facts.id,
            children: children.iter().map(|it| it.facts.id).collect(),
            to_do,
            in_progress,
            done,
        })
    };
    let epics = match is_business {
        true => Vec::new(),
        false => {
            let levels = names.levels();
            let is_epic = |it: &&Row| {
                let level = it.work_type.and_then(|kind| levels.get(&*kind.id));
                level == Some(&1)
            };
            let mut epics: Vec<&Row> = all.iter().filter(is_epic).collect();
            epics.sort_by_key(|it| {
                let rank = match it.rank {
                    Some(Fact::Text(rank)) => Some(rank),
                    _ => None,
                };
                (it.is_done(), rank.is_none(), rank, it.facts.id)
            });
            epics.iter().filter_map(progress).collect()
        }
    };
    let related = match (is_business, space) {
        (true, Some(space)) => related(&all, &space.id, index, now),
        _ => Vec::new(),
    };
    Ok(Summary {
        cards,
        statuses,
        priorities,
        work_types,
        people,
        epics,
        related,
    })
}

/// What the numbers need of a work item. Reading it once is a lot faster than looking up each
/// field where it is counted.
struct Row<'a> {
    facts: &'a Facts,
    status: Option<&'a Named>,
    work_type: Option<&'a Named>,
    priority: Option<&'a Named>,
    assignee: Option<&'a Named>,
    created: Option<&'a Fact>,
    updated: Option<&'a Fact>,
    due: Option<&'a Fact>,
    /// When it got its present status category, or otherwise its resolution.
    since: Option<&'a Fact>,
    rank: Option<&'a Fact>,
    /// The place of its status category.
    category: usize,
}

impl<'a> Row<'a> {
    fn fields<'i>(index: &'i Index, names: &Names) -> [Option<&'i Arc<str>>; 10] {
        let fields = [
            "status",
            "issuetype",
            "priority",
            "assignee",
            "created",
            "updated",
            "duedate",
            "statuscategorychangedate",
            "resolutiondate",
            names.rank_field().unwrap_or_default(),
        ];
        fields.map(|field| index.shared(field))
    }

    fn read(
        facts: &'a Facts,
        fields: &[Option<&Arc<str>>; 10],
        categories: &HashMap<&str, usize>,
    ) -> Row<'a> {
        let [
            status,
            work_type,
            priority,
            assignee,
            created,
            updated,
            due,
            since,
            resolved,
            rank,
        ] = facts.look_up(fields);
        let first = |fact: Option<&'a Fact>| match fact? {
            Fact::Items(items) => items.first(),
            _ => None,
        };
        let status = first(status);
        let category = status.and_then(|it| categories.get(&*it.id));
        Row {
            facts,
            status,
            work_type: first(work_type),
            priority: first(priority),
            assignee: first(assignee),
            created,
            updated,
            due,
            since: since.or(resolved),
            rank,
            category: category.copied().unwrap_or(0),
        }
    }

    fn is_done(&self) -> bool {
        self.category == 2
    }
}

/// What changed last, the newest first, as the changes that people made: one can be about several
/// fields. Those of one moment stay in Jira's order.
pub fn lately(all: &[(u64, Vec<Entry>)], most: usize) -> Vec<(u64, &[Entry])> {
    let changes = all.iter().flat_map(|(item, entries)| {
        let changes = entries.chunk_by(|a, b| a.id == b.id);
        changes.map(move |change| (*item, change))
    });
    let mut changes: Vec<_> = changes.collect();
    changes.sort_by_key(|(_, change)| (Reverse(change[0].at), change[0].id));
    changes.truncate(most);
    changes
}

/// The place of Jira's key for a kind of status.
fn category(key: &str) -> usize {
    match key {
        "done" => 2,
        "indeterminate" => 1,
        _ => 0,
    }
}

impl Slice {
    fn name(&self) -> String {
        let name = self.of.as_ref().map(|it| it.name.to_lowercase());
        name.unwrap_or_default()
    }
}

fn slices<'a>(
    items: impl Iterator<Item = &'a &'a Row<'a>>,
    field: impl Fn(&Row<'a>) -> Option<&'a Named>,
) -> Vec<Slice> {
    let mut all: HashMap<Option<&str>, Slice> = HashMap::new();
    for item in items {
        let of = field(item);
        let slice = all.entry(of.map(|it| &*it.id));
        let slice = slice.or_insert_with(|| Slice {
            of: of.cloned(),
            items: Vec::new(),
        });
        slice.items.push(item.facts.id);
    }
    all.into_values().collect()
}

/// Jira counts everything that people do somewhere, and its API doesn't tell that. So this goes by
/// who a work item belongs to, when something about it changed.
fn related(here: &[Row], space: &str, index: &Index, now: DateTime<Utc>) -> Vec<(String, usize)> {
    fn people(item: &Facts) -> impl Iterator<Item = &Named> {
        let fields = ["assignee", "reporter", "creator"].into_iter();
        fields.filter_map(|field| item.first(field))
    }
    let team = here.iter().flat_map(|it| people(it.facts));
    let team: HashSet<&str> = team.map(|it| &*it.id).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for item in index.iter() {
        let Some(other) = item.first("project").filter(|it| *it.id != *space) else {
            continue;
        };
        let is_recent = matches!(item.get("updated"), Some(Fact::Time(at)) if now - *at <= RELATED);
        if is_recent && people(item).any(|it| team.contains(&*it.id)) {
            *counts.entry(&other.id).or_default() += 1;
        }
    }
    let counts = counts.into_iter().map(|(id, count)| (id.into(), count));
    let mut counts: Vec<(String, usize)> = counts.collect();
    counts.sort_by_cached_key(|(id, count)| (Reverse(*count), id.clone()));
    counts
}

/// The days that a filter on dates is about. `None` for all of them.
pub fn period(test: &Test, names: &Names, today: NaiveDate) -> Option<RangeInclusive<NaiveDate>> {
    let zone = names.zone();
    Calendar { zone, today, names }.period(test)
}

struct Calendar<'a> {
    zone: Tz,
    today: NaiveDate,
    names: &'a Names,
}

impl Calendar<'_> {
    fn day(&self, date: Option<&Fact>) -> Option<NaiveDate> {
        match date? {
            Fact::Date(day) => Some(*day),
            Fact::Time(at) => Some(at.with_timezone(&self.zone).date_naive()),
            _ => None,
        }
    }

    fn is_in(&self, date: Option<&Fact>, dates: &RangeInclusive<NaiveDate>) -> bool {
        self.day(date).is_some_and(|day| dates.contains(&day))
    }

    /// When finished work got its present status category. `None` for other work.
    fn finished(&self, item: &Row) -> Option<NaiveDate> {
        self.day(item.since.filter(|_| item.is_done()))
    }

    /// The days that a filter on dates is about, with today in "the last 7 days". `None` for all
    /// of them.
    fn period(&self, test: &Test) -> Option<RangeInclusive<NaiveDate>> {
        let today = self.today;
        // Months and longer end the day before, so "the last month" isn't a day too long.
        let away = |amount: u32, unit: char, back: bool| -> Option<NaiveDate> {
            let days = |count: u64| match back {
                true => today.checked_sub_days(Days::new(count)),
                false => today.checked_add_days(Days::new(count)),
            };
            let months = |count: u32| {
                let count = Months::new(count);
                match back {
                    true => today.checked_sub_months(count)?.succ_opt(),
                    false => today.checked_add_months(count)?.pred_opt(),
                }
            };
            let amount_long = u64::from(amount);
            match unit {
                'm' => days(amount_long / (24 * 60)),
                'h' => days(amount_long / 24),
                'w' => days((amount_long * 7).saturating_sub(1)),
                'M' => months(amount),
                'y' => months(amount.checked_mul(12)?),
                _ => days(amount_long.saturating_sub(1)),
            }
        };
        Some(match test {
            Test::Dates {
                from: None,
                to: None,
            } => return None,
            Test::Dates { from, to } => {
                from.unwrap_or(NaiveDate::MIN)..=to.unwrap_or(NaiveDate::MAX)
            }
            Test::Last { amount, unit } => {
                let from = away(*amount, *unit, true);
                from.unwrap_or(NaiveDate::MIN).min(today)..=today
            }
            Test::Next { amount, unit } => {
                let to = away(*amount, *unit, false);
                today..=to.unwrap_or(NaiveDate::MAX).max(today)
            }
            Test::ThisWeek => {
                let start = self.names.week_start();
                let since = today.weekday().days_since(start);
                let start = today - Days::new(since.into());
                start..=start + Days::new(6)
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Amsterdam;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        log::Logged,
        model::{Reference, WorkItem},
        query::Choice,
        rows::tests::{EPIC, STORY, SUBTASK, Site, and, item, parent, status},
    };

    /// Thursday, half past twelve at night in Amsterdam. In UTC it is still Wednesday.
    const NOW: &str = "2026-12-23T23:30:00Z";

    fn run(site: &Site, filters: &[FieldFilter]) -> Summary {
        let mut ids: Vec<u64> = site.index.iter().map(|it| it.id).collect();
        ids.retain(|id| *id < 1000);
        ids.sort();
        let now = NOW.parse().unwrap();
        summary(&ids, filters, &site.index, &site.names, now, Amsterdam).unwrap()
    }

    fn done(at: &str) -> Value {
        and(status(2), json!({"statuscategorychangedate": at}))
    }

    fn filter(field: &str, ids: &[Option<&str>]) -> FieldFilter {
        let choice = |id: &Option<&str>| {
            id.map(|id| Choice {
                name: id.into(),
                ids: vec![id.into()],
            })
        };
        FieldFilter {
            field: field.into(),
            test: Test::Any(ids.iter().map(choice).collect()),
        }
    }

    fn dates(from: &str, to: &str) -> FieldFilter {
        FieldFilter {
            field: DATES.into(),
            test: Test::Dates {
                from: from.parse().ok(),
                to: to.parse().ok(),
            },
        }
    }

    /// A site with the fields that a summary is filtered on.
    fn with_fields(items: Vec<WorkItem>) -> Site {
        let mut site = Site::new(items);
        let mut fields = site.store.references_in_order(RefKind::Field).unwrap();
        fields.extend(FILTERS.map(|id| Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: id.into(),
            json: json!({"id": id, "name": id, "clauseNames": [id, id.replace("issue", "")]}),
        }));
        site.store
            .replace_references(RefKind::Field, &fields)
            .unwrap();
        site.names = Names::load(&site.store, "me").unwrap();
        site
    }

    /// What each part is about, with its work items.
    fn show(slices: &[Slice]) -> Vec<(&str, &[u64])> {
        let id = |it: &'static str| it;
        let slices = slices.iter();
        let slices = slices.map(|it| (it.of.as_ref().map_or(id("none"), |of| &*of.id), &*it.items));
        slices.collect()
    }

    fn person(id: &str) -> Value {
        json!({"accountId": id, "displayName": id})
    }

    #[test]
    fn four_cards() {
        // 7 whole days with today start at midnight of the 18th in Amsterdam.
        let (early, late) = ("2026-12-17T22:59:00Z", "2026-12-17T23:01:00Z");
        let old = "2026-01-01T10:00:00Z";
        let story = |id, fields| {
            let all = json!({"created": old, "updated": old});
            item(id, STORY, and(all, fields))
        };
        let site = Site::new(vec![
            story(1, done(early)),
            story(2, done(late)),
            // It was finished before, and is open again.
            story(3, json!({"statuscategorychangedate": late})),
            story(4, json!({"updated": early})),
            story(5, json!({"updated": late})),
            story(6, json!({"created": early})),
            story(7, json!({"created": late})),
            story(8, json!({"duedate": "2026-12-23"})),
            story(9, json!({"duedate": "2026-12-24"})),
            story(10, json!({"duedate": "2026-12-30"})),
            story(11, json!({"duedate": "2026-12-31"})),
            story(12, and(done(old), json!({"duedate": "2026-12-25"}))),
        ]);
        let cards = run(&site, &[]).cards;
        assert_eq!(cards, [vec![2], vec![5], vec![7], vec![9, 10]]);
    }

    #[test]
    fn done_only_two_weeks() {
        let site = Site::new(vec![
            item(1, STORY, done("2026-12-10T22:59:00Z")),
            item(2, STORY, done("2026-12-10T23:01:00Z")),
            item(3, STORY, json!({})),
            item(4, SUBTASK, status(3)),
            // Without that date, by when it was resolved.
            item(
                5,
                STORY,
                and(status(2), json!({"resolutiondate": "2026-12-20T10:00:00Z"})),
            ),
            item(6, STORY, status(2)),
        ]);
        let found = run(&site, &[]);
        let expected: [(&str, &[u64]); 3] = [("1", &[3]), ("3", &[4]), ("2", &[2, 5])];
        assert_eq!(show(&found.statuses), expected);
        let expected: [(&str, &[u64]); 2] = [("11", &[1, 2, 3, 5, 6]), ("12", &[4])];
        assert_eq!(show(&found.work_types), expected);
    }

    #[test]
    fn priorities_in_order() {
        let priority = |id: &str| json!({"priority": {"id": id, "name": "x"}});
        let site = Site::new(vec![
            item(1, STORY, priority("5")),
            item(2, STORY, json!({})),
            item(3, STORY, priority("9")),
            item(4, STORY, priority("5")),
        ]);
        let expected: [(&str, &[u64]); 3] = [("9", &[3]), ("5", &[1, 4]), ("none", &[2])];
        assert_eq!(show(&run(&site, &[]).priorities), expected);
    }

    #[test]
    fn people_and_epics() {
        let of = |id: &str| json!({"assignee": person(id)});
        let site = with_fields(vec![
            item(1, EPIC, status(2)),
            item(2, EPIC, json!({})),
            item(3, EPIC, json!({})),
            item(4, STORY, and(parent(2), of("kim"))),
            item(5, STORY, and(parent(2), and(of("sam"), status(2)))),
            item(6, STORY, and(parent(2), and(of("sam"), status(3)))),
            // Not a direct child of the epic.
            item(7, SUBTASK, and(parent(4), of("sam"))),
        ]);
        let found = run(&site, &[]);
        let expected: [(&str, &[u64]); 3] = [("sam", &[6, 7]), ("kim", &[4]), ("none", &[2, 3])];
        assert_eq!(show(&found.people), expected);
        let progress = |item, children: &[u64], [to_do, in_progress, done]: [usize; 3]| Progress {
            item,
            children: children.into(),
            to_do,
            in_progress,
            done,
        };
        let expected = [
            progress(2, &[4, 5, 6], [1, 1, 1]),
            progress(3, &[], [0; 3]),
            progress(1, &[], [0; 3]),
        ];
        assert_eq!(found.epics, expected);
        assert!(found.related.is_empty());

        // With a filter, an epic shows when it passes itself or one of its children does.
        let found = run(&site, &[filter("assignee", &[Some("kim")])]);
        assert_eq!(found.epics, [progress(2, &[4], [1, 0, 0])]);
    }

    #[test]
    fn filters() {
        let old = "2026-01-01T10:00:00Z";
        let all = json!({"assignee": person("kim"), "priority": {"id": "9", "name": "x"},
            "created": old, "updated": old});
        let site = with_fields(vec![
            item(1, STORY, and(parent(3), all.clone())),
            item(2, SUBTASK, and(all.clone(), status(3))),
            item(3, EPIC, json!({"created": old, "updated": old})),
            item(
                4,
                STORY,
                and(all.clone(), json!({"created": "2026-10-05T10:00:00Z"})),
            ),
            item(
                5,
                STORY,
                and(all.clone(), json!({"updated": "2026-10-31T10:00:00Z"})),
            ),
            item(6, STORY, and(all.clone(), json!({"duedate": "2026-10-01"}))),
            item(7, STORY, and(all.clone(), done("2026-10-10T10:00:00Z"))),
            item(
                8,
                STORY,
                and(
                    done("2026-10-10T10:00:00Z"),
                    json!({"created": old, "updated": "2026-10-10T10:00:00Z"}),
                ),
            ),
        ]);
        let left = |filters: &[FieldFilter]| {
            let slices = run(&site, filters).work_types.into_iter();
            let mut ids: Vec<u64> = slices.flat_map(|it| it.items).collect();
            ids.sort();
            ids
        };
        let kim = || filter("assignee", &[Some("kim")]);
        let october = || dates("2026-10-01", "2026-10-31");
        assert_eq!(left(&[]).len(), 8);
        assert_eq!(left(&[kim()]), [1, 2, 4, 5, 6, 7]);
        assert_eq!(left(&[filter("assignee", &[None])]), [3, 8]);
        assert_eq!(
            left(&[filter("issuetype", &[Some("10"), Some("12")])]),
            [2, 3]
        );
        assert_eq!(left(&[filter("status", &[Some("3")])]), [2]);
        assert_eq!(left(&[filter("parent", &[Some("3")])]), [1]);
        assert_eq!(left(&[filter("priority", &[None])]), [3, 8]);
        assert_eq!(left(&[october()]), [4, 5, 6, 7, 8]);
        assert_eq!(left(&[october(), kim()]), [4, 5, 6, 7]);
        assert_eq!(left(&[dates("2026-10-31", "")]), [5]);

        let found = run(&site, &[october()]);
        assert_eq!(found.cards, [vec![7, 8], vec![5, 8], vec![4], vec![6]]);
        // Also what was finished longer ago than two weeks.
        let expected: [(&str, &[u64]); 2] = [("1", &[4, 5, 6]), ("2", &[7, 8])];
        assert_eq!(show(&found.statuses), expected);
    }

    #[test]
    fn periods() {
        let site = Site::new(Vec::new());
        let days = Calendar {
            zone: Amsterdam,
            today: "2026-12-24".parse().unwrap(),
            names: &site.names,
        };
        let last = |amount, unit| Test::Last { amount, unit };
        let next = |amount, unit| Test::Next { amount, unit };
        for (test, from, to) in [
            (last(7, 'd'), "2026-12-18", "2026-12-24"),
            (last(1, 'd'), "2026-12-24", "2026-12-24"),
            (last(0, 'd'), "2026-12-24", "2026-12-24"),
            (last(2, 'w'), "2026-12-11", "2026-12-24"),
            (last(1, 'M'), "2026-11-25", "2026-12-24"),
            (last(1, 'y'), "2025-12-25", "2026-12-24"),
            (last(5, 'h'), "2026-12-24", "2026-12-24"),
            (next(7, 'd'), "2026-12-24", "2026-12-30"),
            (next(1, 'M'), "2026-12-24", "2027-01-23"),
            (Test::ThisWeek, "2026-12-21", "2026-12-27"),
        ] {
            let expected = from.parse().unwrap()..=to.parse().unwrap();
            assert_eq!(days.period(&test), Some(expected), "{from}");
        }
        for unit in ['m', 'h', 'd', 'w', 'M', 'y'] {
            let from = days.period(&last(999_999_999, unit)).unwrap();
            assert!(from.contains(&"1990-01-01".parse().unwrap()), "{unit}");
            assert!(days.period(&next(999_999_999, unit)).is_some());
        }
        assert_eq!(days.period(&Test::Any(Vec::new())), None);
    }

    #[test]
    fn related_spaces() {
        let at = |id: u64, space: u64, updated: &str, more: Value| -> WorkItem {
            let project = json!({"project": {"id": space.to_string(), "key": "X", "name": "X"},
                "updated": updated});
            item(id, STORY, and(project, more))
        };
        let (new, old) = ("2026-11-24T00:00:00Z", "2026-11-23T00:00:00Z");
        let mut site = Site::new(vec![
            at(1, 1, old, json!({"assignee": person("kim")})),
            at(2, 1, old, json!({"creator": person("sam")})),
            at(1001, 2, new, json!({"reporter": person("kim")})),
            at(1002, 3, new, json!({"assignee": person("sam")})),
            at(1003, 3, new, json!({"creator": person("kim")})),
            at(1004, 4, old, json!({"assignee": person("kim")})),
            at(1005, 5, new, json!({"assignee": person("alex")})),
        ]);
        assert!(run(&site, &[]).related.is_empty());
        let space = Reference {
            kind: RefKind::Space,
            id: "1".into(),
            name: "Marketing".into(),
            json: json!({"id": "1", "key": "MK", "projectTypeKey": "business"}),
        };
        site.store
            .replace_references(RefKind::Space, &[space])
            .unwrap();
        site.names = Names::load(&site.store, "me").unwrap();
        let expected = [("3".to_string(), 2), ("2".to_string(), 1)];
        assert_eq!(run(&site, &[]).related, expected);
    }

    #[test]
    fn newest_first() {
        let entry = |id: u64, at: i64, field| Entry {
            id,
            at: DateTime::from_timestamp(at, 0).unwrap(),
            by: None,
            field,
            from: None,
            to: None,
        };
        let mut all = vec![
            (
                1,
                vec![
                    entry(10, 100, Logged::Status),
                    entry(12, 300, Logged::Status),
                    entry(12, 300, Logged::Resolution),
                ],
            ),
            (
                2,
                vec![entry(11, 300, Logged::Labels), entry(9, 200, Logged::Flag)],
            ),
        ];
        let found = |all: &[(u64, Vec<Entry>)], most| -> Vec<(u64, u64, usize)> {
            let changes = lately(all, most).into_iter();
            changes
                .map(|(item, change)| (item, change[0].id, change.len()))
                .collect()
        };
        assert_eq!(
            found(&all, 9),
            [(2, 11, 1), (1, 12, 2), (2, 9, 1), (1, 10, 1)]
        );
        all.extend((3..60).map(|item| (item, vec![entry(item, item as i64, Logged::Status)])));
        assert_eq!(found(&all, 50).len(), 50);
        assert_eq!(found(&all, 5)[4], (59, 59, 1));
    }

    /// In a release build: `cargo test --release -p jirst-core -- --ignored summary`.
    #[test]
    #[ignore = "only means something in a release build"]
    fn ten_thousand_in_time() {
        let site = Site::large();
        let ids: Vec<u64> = site.index.iter().map(|it| it.id).collect();
        let now = NOW.parse().unwrap();
        let took = crate::rows::tests::best_of_ten(|| {
            summary(&ids, &[], &site.index, &site.names, now, Amsterdam).unwrap();
        });
        println!("summary: {took:?}");
        assert!(took.as_millis() < 20);
    }
}
