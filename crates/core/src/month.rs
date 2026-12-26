//! Work items, sprints and versions to the weeks of a month.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeDelta, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    board::Sprint,
    facts::{Facts, Index},
    jql::Names,
    model::RefKind,
    query::Basic,
    rows::{Row, RowsView, rows},
    site_changes::{SprintForm, VersionForm},
    spans::{DateRules, From, Grip, Span, spans, sprint_days, start_field},
    sprints::on_the_clock,
};

const DUE: &str = "duedate";

/// How someone wants to see a calendar.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarView {
    /// `None` is that of the site.
    pub first_day: Option<Weekday>,
    pub weekends: bool,
    pub sprints: bool,
    pub versions: bool,
    /// The ids of other spaces, whose versions show too.
    pub spaces: Vec<String>,
    pub filter: Basic,
}

impl Default for CalendarView {
    fn default() -> CalendarView {
        CalendarView {
            first_day: None,
            weekends: true,
            sprints: false,
            versions: false,
            spaces: Vec::new(),
            filter: Basic::default(),
        }
    }
}

/// Something on a calendar, by its id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    Item(u64),
    Sprint(u64),
    Version(String),
}

/// An entry with its first and last day.
pub type Placed = (Entry, NaiveDate, NaiveDate);

/// The part of an entry that is in one week.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub entry: Entry,
    /// Two pieces on the same day are never on the same line.
    pub line: usize,
    /// The first and last day in this week, from 0 to 6.
    pub first: usize,
    pub last: usize,
    /// Whether the entry begins and ends in this week.
    pub begins: bool,
    pub ends: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Week {
    pub monday_or_first: NaiveDate,
    pub pieces: Vec<Piece>,
}

impl Week {
    pub fn day(&self, at: usize) -> NaiveDate {
        later(self.monday_or_first, at as i64)
    }
}

/// The same day at the ends of the calendar, which nobody reaches.
fn later(day: NaiveDate, days: i64) -> NaiveDate {
    let time = TimeDelta::try_days(days);
    time.and_then(|time| day.checked_add_signed(time))
        .unwrap_or(day)
}

/// The weeks that have a day of this month, with the days of the months next to it. Sprints come
/// first, then versions, then the longest work items. Equal ones stay in the order of `entries`.
pub fn month(entries: &[Placed], month: NaiveDate, first_day: Weekday) -> Vec<Week> {
    let first = month.with_day(1).unwrap_or(month);
    let next = first + Months::new(1);
    let mut order: Vec<&Placed> = entries.iter().collect();
    order.sort_by_key(|(entry, start, end)| match entry {
        Entry::Sprint(_) => (0, Reverse(0)),
        Entry::Version(_) => (1, Reverse(0)),
        Entry::Item(_) => (2, Reverse((*end - *start).num_days())),
    });
    let mut weeks = Vec::new();
    let mut monday = first.week(first_day).first_day();
    while monday < next {
        let sunday = monday + Days::new(6);
        // The days that are taken, per line.
        let mut lines: Vec<u8> = Vec::new();
        let here = order
            .iter()
            .filter(|(_, start, end)| *start <= sunday && *end >= monday);
        let pieces = here.map(|(entry, start, end)| {
            let at = |day: NaiveDate| (day - monday).num_days().clamp(0, 6) as usize;
            let (first, last) = (at(*start), at(*end));
            let days = (first..=last).fold(0u8, |days, day| days | 1 << day);
            let free = lines.iter().position(|taken| taken & days == 0);
            let line = free.unwrap_or(lines.len());
            match free {
                Some(line) => lines[line] |= days,
                None => lines.push(days),
            }
            Piece {
                entry: entry.clone(),
                line,
                first,
                last,
                begins: *start >= monday,
                ends: *end <= sunday,
            }
        });
        weeks.push(Week {
            monday_or_first: monday,
            pieces: pieces.collect(),
        });
        monday = monday + Days::new(7);
    }
    weeks
}

/// The same time on the clock, this many days later.
pub fn shift(at: DateTime<Utc>, days: i64, zone: Tz) -> DateTime<Utc> {
    let local = at.with_timezone(&zone).naive_local();
    on_the_clock(later(local.date(), days).and_time(local.time()), zone)
}

/// How many days an entry really moves. An edge can't pass the other one.
pub fn allowed((start, end): (Option<NaiveDate>, NaiveDate), grip: Grip, days: i64) -> i64 {
    // One that starts after its end shows on its end.
    let start = start.filter(|start| *start <= end);
    let length = start.map(|start| (end - start).num_days());
    match grip {
        Grip::Whole => days,
        Grip::Start => days.min(length.unwrap_or(0)),
        Grip::End => days.max(length.map_or(i64::MIN, |length| -length)),
    }
}

/// The dates after dragging an entry this many days.
pub fn moved(
    span: (Option<NaiveDate>, NaiveDate),
    grip: Grip,
    days: i64,
) -> (Option<NaiveDate>, NaiveDate) {
    let (start, end) = span;
    let days = allowed(span, grip, days);
    match grip {
        _ if days == 0 => span,
        Grip::Whole => (start.map(|start| later(start, days)), later(end, days)),
        Grip::Start => {
            let shown = start.filter(|start| *start <= end).unwrap_or(end);
            (Some(later(shown, days)), end)
        }
        Grip::End => (start, later(end, days)),
    }
}

/// `days` is what [`allowed`] gives for the days on screen.
pub fn moved_sprint(from: &SprintForm, grip: Grip, days: i64, zone: Tz) -> SprintForm {
    let mut to = from.clone();
    if grip != Grip::End {
        to.start = from.start.map(|at| shift(at, days, zone));
    }
    if grip != Grip::Start {
        to.end = from.end.map(|at| shift(at, days, zone));
    }
    to
}

/// The same, so that the sprint ends on `last` on the screen, with the days it then shows on. When
/// another sprint of its board starts on `last`, that is the day before, as in [`sprint_days`].
pub fn landed_sprint(
    id: u64,
    from: &SprintForm,
    grip: Grip,
    days: i64,
    last: NaiveDate,
    names: &Names,
) -> (SprintForm, Option<(NaiveDate, NaiveDate)>) {
    let zone = names.zone();
    let mut to = moved_sprint(from, grip, days, zone);
    let mut all: Vec<_> = names.sprints().into_iter().map(|(it, _)| it).collect();
    let mut shown = |to: &SprintForm| {
        if let Some(sprint) = all.iter_mut().find(|it| it.id == id) {
            (sprint.start, sprint.end) = (to.start, to.end);
        }
        sprint_days(&all, zone).get(&id).copied()
    };
    let day = |at: DateTime<Utc>| at.with_timezone(&zone).date_naive();
    if grip != Grip::Start && shown(&to).is_some_and(|(_, end)| end != last) {
        to.end = to
            .end
            .map(|end| shift(end, (last - day(end)).num_days(), zone));
    }
    // Jira wants it to last for a while, also when it starts and ends on one day.
    if let (Some(start), Some(end)) = (to.start, to.end)
        && end <= start
    {
        let (hour, midnight) = (TimeDelta::hours(1), chrono::NaiveTime::MIN);
        if grip == Grip::Start {
            let first = on_the_clock(day(end).and_time(midnight), zone);
            to.start = Some(first.max(end - hour));
            to.end = Some(if end > first { end } else { first + hour });
        } else {
            let next = on_the_clock(later(day(start), 1).and_time(midnight), zone);
            to.end = Some((start + hour).min(next - TimeDelta::seconds(1)));
        }
    }
    let shown = shown(&to);
    (to, shown)
}

pub fn moved_version(from: &VersionForm, grip: Grip, days: i64) -> VersionForm {
    let Some(release) = from.release else {
        return from.clone();
    };
    let (start, release) = moved((from.start, release), grip, days);
    VersionForm {
        start,
        release: Some(release),
        ..from.clone()
    }
}

/// Everything that a calendar can show, before it is cut into weeks.
#[derive(Default)]
pub struct Contents {
    /// Work items by rank.
    pub entries: Vec<Placed>,
    /// The own dates of `entries`, and of the work items that the filter hides. A start can be
    /// after the end.
    pub dates: HashMap<Entry, (Option<NaiveDate>, NaiveDate)>,
    /// The work items without a due date, by rank. The filter doesn't count for these.
    pub unscheduled: Vec<u64>,
    /// The start dates of those.
    pub starts: HashMap<u64, NaiveDate>,
    /// The id of the field "Start date".
    pub start_field: Option<String>,
}

/// The calendar of a space. `passes` is what [`Basic::passes`] gives for the filter of the view.
pub fn contents(
    space: &str,
    view: &CalendarView,
    index: &Index,
    names: &Names,
    passes: impl Fn(&Facts) -> bool,
) -> Contents {
    let start = start_field(&names.fields());
    let rules = DateRules {
        start: start.clone().unwrap_or_default(),
        end: DUE.into(),
        parents: vec![From::Own],
        others: vec![From::Own],
    };
    let here = index.iter().filter(|it| it.has("project", space));
    let items: Vec<u64> = here.map(|it| it.id).collect();
    let spans = spans(&items, &rules, index, names, names.zone());
    let is_its = |sprint: &Sprint| names.space_of_board(sprint.board).as_deref() == Some(space);
    let own = view.versions.then_some(space);
    let others = view.spaces.iter().map(String::as_str);
    let spaces = own.into_iter().chain(others.filter(|it| *it != space));
    let mut found = Contents {
        start_field: start,
        ..Contents::default()
    };
    found.add_sprints(view, is_its, names);
    found.add_versions(spaces, names);
    found.add_items(&items, &spans, index, names, passes);
    found
}

/// What the calendar of a plan shows.
pub struct OfPlan<'a> {
    pub items: &'a [u64],
    pub rules: &'a DateRules,
    /// Dates that come from children don't count, because nobody chose those.
    pub spans: &'a HashMap<u64, Span>,
    pub sprints: &'a HashSet<u64>,
    /// Those whose versions show.
    pub spaces: &'a [String],
}

/// The calendar of a plan, as [`contents`].
pub fn contents_of_plan(
    plan: &OfPlan,
    view: &CalendarView,
    index: &Index,
    names: &Names,
    passes: impl Fn(&Facts) -> bool,
) -> Contents {
    let start = plan.rules.start.clone();
    let mut found = Contents {
        start_field: (!start.is_empty()).then_some(start),
        ..Contents::default()
    };
    found.add_sprints(view, |sprint| plan.sprints.contains(&sprint.id), names);
    let spaces = plan.spaces.iter().filter(|_| view.versions);
    found.add_versions(spaces.map(String::as_str), names);
    let chosen = |side: Option<(NaiveDate, From)>| side.filter(|it| it.1 != From::Children);
    let spans = plan.items.iter().filter_map(|id| {
        let span = plan.spans.get(id)?;
        let span = Span {
            start: chosen(span.start),
            end: chosen(span.end),
            ..Span::default()
        };
        Some((*id, span))
    });
    found.add_items(plan.items, &spans.collect(), index, names, passes);
    found
}

impl Contents {
    fn add(&mut self, entry: Entry, start: Option<NaiveDate>, end: NaiveDate) {
        let first = start.filter(|start| *start <= end).unwrap_or(end);
        self.entries.push((entry.clone(), first, end));
        self.dates.insert(entry, (start, end));
    }

    fn add_sprints(
        &mut self,
        view: &CalendarView,
        is_its: impl Fn(&Sprint) -> bool,
        names: &Names,
    ) {
        if !view.sprints {
            return;
        }
        let all = names.sprints();
        let sprints: Vec<_> = all.into_iter().map(|(sprint, _)| sprint).collect();
        // By all of them, because one of another board can be the next one.
        let days = sprint_days(&sprints, names.zone());
        for sprint in &sprints {
            if is_its(sprint)
                && let Some((start, end)) = days.get(&sprint.id)
            {
                self.add(Entry::Sprint(sprint.id), Some(*start), *end);
            }
        }
    }

    fn add_versions<'a>(&mut self, spaces: impl Iterator<Item = &'a str>, names: &Names) {
        for space in spaces {
            for (id, json) in names.versions_of(space) {
                let (start, release) = names.version_dates(id);
                if let Some(release) = release.filter(|_| json["archived"] != true) {
                    self.add(Entry::Version(id.into()), start, release);
                }
            }
        }
    }

    fn add_items(
        &mut self,
        items: &[u64],
        spans: &HashMap<u64, Span>,
        index: &Index,
        names: &Names,
        passes: impl Fn(&Facts) -> bool,
    ) {
        let flat = RowsView {
            nested: false,
            ..RowsView::default()
        };
        for row in rows(items, None, &flat, false, index, names).rows {
            let Row::Item { id, .. } = row else { continue };
            let Some((item, span)) = index.item(id).zip(spans.get(&id)) else {
                continue;
            };
            let start = span.start.map(|it| it.0);
            match span.end {
                None => {
                    self.unscheduled.push(id);
                    self.starts.extend(start.map(|start| (id, start)));
                }
                Some((end, _)) if passes(item) => {
                    self.add(Entry::Item(id), start, end);
                }
                Some((end, _)) => {
                    self.dates.insert(Entry::Item(id), (start, end));
                }
            }
        }
    }
}

/// The number of work items of a sprint that are to do, in progress and done.
pub fn sprint_counts(sprint: u64, index: &Index, names: &Names) -> [usize; 3] {
    let (field, id) = (names.sprint_field().unwrap_or_default(), sprint.to_string());
    let mut counts = [0; 3];
    for item in index.iter().filter(|it| it.has(field, &id)) {
        counts[crate::releases::part(item, names)] += 1;
    }
    counts
}

impl Names {
    /// The id of the space that a board belongs to.
    pub fn space_of_board(&self, board: u64) -> Option<String> {
        let (_, json) = self.thing(RefKind::Board, &board.to_string())?;
        match &json["location"]["projectId"] {
            Value::Number(id) => Some(id.to_string()),
            Value::String(id) => Some(id.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Amsterdam;
    use serde_json::json;

    use super::*;
    use crate::{
        query::{Choice, FieldFilter, Test},
        rows::tests::{END, RANK, START, STORY, Site, and, item},
    };

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn placed(id: u64, start: &str, end: &str) -> Placed {
        (Entry::Item(id), day(start), day(end))
    }

    fn starts(at: &str, first_day: Weekday) -> Vec<String> {
        let weeks = month(&[], day(at), first_day);
        let day = |week: &Week| week.monday_or_first.format("%m-%d").to_string();
        weeks.iter().map(day).collect()
    }

    /// Such as `1:0 2-6>` for work item 1 on line 0, from the third day on and into the next week.
    fn show(week: &Week) -> Vec<String> {
        let pieces = week.pieces.iter().map(|it| {
            let id = match &it.entry {
                Entry::Item(id) => id.to_string(),
                Entry::Sprint(id) => format!("s{id}"),
                Entry::Version(id) => format!("v{id}"),
            };
            let (begins, ends) = (
                if it.begins { "" } else { "<" },
                if it.ends { "" } else { ">" },
            );
            format!("{id}:{} {begins}{}-{}{ends}", it.line, it.first, it.last)
        });
        pieces.collect()
    }

    #[test]
    fn weeks_of_a_month() {
        let monday = ["02-01", "02-08", "02-15", "02-22"];
        assert_eq!(starts("2027-02-14", Weekday::Mon), monday);
        let sunday = ["01-31", "02-07", "02-14", "02-21", "02-28"];
        assert_eq!(starts("2027-02-01", Weekday::Sun), sunday);
        let saturday = ["01-30", "02-06", "02-13", "02-20", "02-27"];
        assert_eq!(starts("2027-02-28", Weekday::Sat), saturday);
        // A leap year.
        let leap = ["01-31", "02-07", "02-14", "02-21", "02-28"];
        assert_eq!(starts("2028-02-01", Weekday::Mon), leap);
        assert_eq!(starts("2027-05-01", Weekday::Mon).len(), 6);
        assert_eq!(starts("2026-12-31", Weekday::Mon).last().unwrap(), "12-28");
        let week = &month(&[], day("2027-02-01"), Weekday::Mon)[0];
        assert_eq!(week.day(6), day("2027-02-07"));
    }

    #[test]
    fn pieces_over_weeks() {
        let all = [
            placed(1, "2027-02-04", "2027-02-13"),
            placed(2, "2027-02-06", "2027-02-08"),
            placed(3, "2027-02-02", "2027-02-02"),
            placed(4, "2027-02-08", "2027-02-08"),
            placed(5, "2027-03-20", "2027-03-20"),
            // Around the whole month.
            placed(6, "2026-01-01", "2028-01-01"),
        ];
        let weeks = month(&all, day("2027-02-01"), Weekday::Mon);
        assert_eq!(
            show(&weeks[0]),
            ["6:0 <0-6>", "1:1 3-6>", "2:2 5-6>", "3:1 1-1"]
        );
        assert_eq!(
            show(&weeks[1]),
            ["6:0 <0-6>", "1:1 <0-5", "2:2 <0-0", "4:3 0-0"]
        );
        assert_eq!(show(&weeks[3]), ["6:0 <0-6>"]);
        for week in &weeks {
            for (at, one) in week.pieces.iter().enumerate() {
                let others = week.pieces[at + 1..].iter();
                for other in others.filter(|it| it.line == one.line) {
                    assert!(one.last < other.first || other.last < one.first);
                }
            }
        }
    }

    #[test]
    fn order_in_a_day() {
        let on = "2027-02-03";
        let all = [
            placed(1, on, on),
            placed(2, on, "2027-02-05"),
            placed(3, on, on),
            (Entry::Version("7".into()), day(on), day(on)),
            (Entry::Sprint(9), day(on), day(on)),
        ];
        let weeks = month(&all, day(on), Weekday::Mon);
        let order = ["s9:0 2-2", "v7:1 2-2", "2:2 2-4", "1:3 2-2", "3:4 2-2"];
        assert_eq!(show(&weeks[0]), order);
    }

    #[test]
    fn moving() {
        let go = |start: &str, end: &str, grip, days| {
            let start = (!start.is_empty()).then(|| day(start));
            let (start, end) = moved((start, day(end)), grip, days);
            let start = start.map_or("-".into(), |it| it.format("%m-%d").to_string());
            format!("{start} {}", end.format("%m-%d"))
        };
        let (from, to) = ("2027-03-26", "2027-03-29");
        // The clock changes on the 28th.
        assert_eq!(go(from, to, Grip::Whole, 3), "03-29 04-01");
        assert_eq!(go(from, to, Grip::Whole, -30), "02-24 02-27");
        assert_eq!(go(from, to, Grip::Start, 2), "03-28 03-29");
        assert_eq!(go(from, to, Grip::Start, 9), "03-29 03-29");
        assert_eq!(go(from, to, Grip::End, -9), "03-26 03-26");
        assert_eq!(go(from, to, Grip::End, 1), "03-26 03-30");
        // Without a start.
        assert_eq!(go("", to, Grip::Whole, 2), "- 03-31");
        assert_eq!(go("", to, Grip::End, -5), "- 03-24");
        assert_eq!(go("", to, Grip::Start, -2), "03-27 03-29");
        assert_eq!(go("", to, Grip::Start, 2), "- 03-29");
        // It starts after its end, and shows on its end.
        assert_eq!(go(to, from, Grip::Whole, 1), "03-30 03-27");
        assert_eq!(go(to, from, Grip::Start, -1), "03-25 03-26");
        assert_eq!(go(to, from, Grip::End, -5), "03-29 03-21");
        assert_eq!(go(to, from, Grip::Whole, 0), "03-29 03-26");
        assert_eq!(go(from, to, Grip::Whole, i64::MAX), "03-26 03-29");
    }

    #[test]
    fn sprint_over_a_clock_change() {
        let at = |text: &str| Some(text.parse::<DateTime<Utc>>().unwrap());
        // From 09:00 to 17:00 in winter time.
        let from = SprintForm {
            start: at("2027-03-15T08:00:00Z"),
            end: at("2027-03-26T16:00:00Z"),
            ..SprintForm::default()
        };
        let to = moved_sprint(&from, Grip::Whole, 7, Amsterdam);
        assert!(to.start == at("2027-03-22T08:00:00Z"));
        assert!(to.end == at("2027-04-02T15:00:00Z"));
        let to = moved_sprint(&from, Grip::End, 7, Amsterdam);
        assert!(to.start == from.start && to.end == at("2027-04-02T15:00:00Z"));
        let to = moved_sprint(&from, Grip::Start, -1, Amsterdam);
        assert!(to.start == at("2027-03-14T08:00:00Z") && to.end == from.end);
    }

    /// Sprint 1 ends on the day on which 2 starts, so it shows until the day before.
    #[test]
    fn a_sprint_lands_where_it_was_shown() {
        let mut s = Site::new(Vec::new());
        let sprint = |id: u64, start: &str, end: &str| {
            let json = json!({"id": id.to_string(), "name": "S", "state": "future", "originBoardId": 10,
                "startDate": format!("{start}T09:00:00Z"), "endDate": format!("{end}T09:00:00Z")});
            crate::model::Reference {
                kind: RefKind::Sprint,
                id: id.to_string(),
                name: "S".into(),
                json,
            }
        };
        let all = [
            sprint(1, "2027-03-01", "2027-03-15"),
            sprint(2, "2027-03-15", "2027-03-29"),
        ];
        s.store.replace_references(RefKind::Sprint, &all).unwrap();
        let names = Names::load(&s.store, "me").unwrap();
        let from = SprintForm::of(&all[0].json);
        let go = |grip, days, last: &str| {
            let (to, shown) = landed_sprint(1, &from, grip, days, day(last), &names);
            let (first, last) = shown.unwrap();
            let day = |at: Option<DateTime<Utc>>| at.unwrap().format("%m-%d %H:%M").to_string();
            let shown = format!("{} {}", first.format("%d"), last.format("%d"));
            format!("{} to {}, {shown}", day(to.start), day(to.end))
        };
        assert_eq!(
            go(Grip::Whole, 7, "2027-03-21"),
            "03-08 09:00 to 03-21 09:00, 08 21"
        );
        assert_eq!(
            go(Grip::Whole, 0, "2027-03-14"),
            "03-01 09:00 to 03-15 09:00, 01 14"
        );
        // The day on which the other one starts stays that one's.
        assert_eq!(
            go(Grip::End, 1, "2027-03-15"),
            "03-01 09:00 to 03-15 09:00, 01 14"
        );
        assert_eq!(
            go(Grip::End, 2, "2027-03-16"),
            "03-01 09:00 to 03-16 09:00, 01 16"
        );
        // To one day, it still lasts for a while.
        assert_eq!(
            go(Grip::End, -13, "2027-03-01"),
            "03-01 09:00 to 03-01 10:00, 01 01"
        );
    }

    #[test]
    fn moving_a_version() {
        let from = VersionForm {
            name: "2.0".into(),
            release: Some(day("2027-03-05")),
            ..VersionForm::default()
        };
        let to = moved_version(&from, Grip::Whole, 2);
        assert!(to.release == Some(day("2027-03-07")) && to.start.is_none() && to.name == "2.0");
        let to = moved_version(&from, Grip::Start, -2);
        assert!(to.release == from.release && to.start == Some(day("2027-03-03")));
    }

    fn dates(start: &str, end: &str, rank: &str) -> Value {
        let mut fields = json!({RANK: rank});
        for (field, text) in [(START, start), (END, end)] {
            if !text.is_empty() {
                fields[field] = json!(text);
            }
        }
        fields
    }

    fn in_space(id: &str, fields: Value) -> Value {
        and(fields, json!({"project": {"id": id, "name": "x"}}))
    }

    #[test]
    fn start_after_due() {
        let late = in_space("1", dates("2027-02-09", "2027-02-03", "0|a"));
        let site = Site::new(vec![item(1, STORY, late)]);
        let view = CalendarView::default();
        let found = contents("1", &view, &site.index, &site.names, |_| true);
        assert_eq!(found.entries, [placed(1, "2027-02-03", "2027-02-03")]);
        let own = (Some(day("2027-02-09")), day("2027-02-03"));
        assert_eq!(found.dates[&Entry::Item(1)], own);
    }

    #[test]
    fn what_is_on_it() {
        let site = Site::new(vec![
            item(1, STORY, in_space("1", dates("", "2027-02-03", "0|c"))),
            item(
                2,
                STORY,
                and(
                    in_space("1", dates("2027-02-01", "2027-02-03", "0|b")),
                    json!({"description": {"type": "doc", "version": 1, "content": [
                        {"type": "paragraph", "content": [{"type": "text", "text": "Roof tiles"}]},
                    ]}}),
                ),
            ),
            // Only a start date isn't enough, as in Jira.
            item(3, STORY, in_space("1", dates("2027-02-01", "", "0|d"))),
            item(4, STORY, in_space("1", dates("", "", "0|a"))),
            item(5, STORY, in_space("2", dates("", "2027-02-03", "0|a"))),
        ]);
        let mut view = CalendarView::default();
        let show = |view: &CalendarView| {
            let (index, names) = (&site.index, &site.names);
            let filter = &view.filter;
            let passes = filter.passes(index, Some(&site.store), names, Utc::now());
            contents("1", view, index, names, passes)
        };
        let found = show(&view);
        let both = [
            placed(2, "2027-02-01", "2027-02-03"),
            placed(1, "2027-02-03", "2027-02-03"),
        ];
        assert_eq!(found.entries, both);
        assert_eq!(found.unscheduled, [4, 3]);
        assert_eq!(found.start_field.as_deref(), Some(START));

        let key = site.index.item(1).unwrap().key.to_string();
        view.filter.text = key.to_lowercase();
        assert_eq!(show(&view).entries, both[1..]);
        view.filter.text = "roof til".into();
        assert_eq!(show(&view).entries, both[..1]);
        view.filter.text = "\"roof tiles\"".into();
        assert_eq!(show(&view).entries, both[..1]);
        // A phrase is about words next to each other.
        view.filter.text = "\"tiles roof\"".into();
        assert!(show(&view).entries.is_empty());
        view.filter.text = "no such words".into();
        assert!(show(&view).entries.is_empty());
        view.filter = Basic {
            fields: vec![FieldFilter {
                field: "assignee".into(),
                test: Test::Any(vec![Some(Choice {
                    name: "Kim".into(),
                    ids: vec!["kim".into()],
                })]),
            }],
            ..Basic::default()
        };
        let found = show(&view);
        assert!(found.entries.is_empty() && found.unscheduled.len() == 2);
    }

    #[test]
    fn a_view_of_another_version() {
        let view: CalendarView = serde_json::from_str(r#"{"sprints": true, "new": 1}"#).unwrap();
        assert!(view.sprints && view.weekends && view.first_day.is_none());
        let text = serde_json::to_string(&view).unwrap();
        assert!(serde_json::from_str::<CalendarView>(&text).unwrap() == view);
    }

    #[test]
    #[ignore = "run in release"]
    fn ten_thousand_in_time() {
        let site = Site::large();
        let view = CalendarView::default();
        let took = crate::rows::tests::best_of_ten(|| {
            let found = contents("1", &view, &site.index, &site.names, |_| true);
            month(&found.entries, day("2027-02-01"), Weekday::Mon);
        });
        println!("{took:?}");
        assert!(took.as_millis() < 60);
    }
}
