//! The names and dates that Jirst suggests for a sprint, and what counts as done in it.

use chrono::{DateTime, Days, NaiveDateTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;

use crate::{
    backlog::List,
    board::Column,
    facts::{Facts, Index},
    jql::Names,
    site_changes::SprintForm,
};

/// How long a sprint is when there was none before it.
const WEEKS: u8 = 2;

/// The name for the next sprint, after that of the last one. Skips the ones in `taken`. `space` is
/// a key.
pub fn next_name(last: Option<&str>, taken: &[&str], space: &str) -> String {
    let Some(last) = last.map(str::trim).filter(|last| !last.is_empty()) else {
        return next_free(&format!("{space} Sprint "), 1, 0, taken);
    };
    let start = last.trim_end_matches(|it: char| it.is_ascii_digit());
    let digits = &last[start.len()..];
    match digits.parse::<u64>().ok().and_then(|it| it.checked_add(1)) {
        Some(next) => next_free(start, next, digits.len(), taken),
        None => next_free(&format!("{last} "), 2, 0, taken),
    }
}

/// `width` keeps the zeros in front, as in "Sprint 09".
fn next_free(start: &str, first: u64, width: usize, taken: &[&str]) -> String {
    let name = |number: u64| format!("{start}{number:0width$}");
    let is_free = |name: &String| !taken.iter().any(|it| it.trim() == name);
    let mut names = (first..=u64::MAX).map(name);
    names.find(is_free).unwrap_or_else(|| name(first))
}

/// When a sprint that starts now begins and ends: as long as the last one, or two weeks.
pub fn suggest(
    last: Option<&SprintForm>,
    now: DateTime<Utc>,
    zone: Tz,
) -> (DateTime<Utc>, DateTime<Utc>) {
    let local = |time: DateTime<Utc>| time.with_timezone(&zone).naive_local();
    // By the clock on the wall, so the hour that comes or goes in spring and autumn doesn't count.
    let lasted = last.and_then(|last| Some(local(last.end?) - local(last.start?)));
    let lasted = lasted.filter(|lasted| *lasted > TimeDelta::zero());
    let end = lasted.and_then(|lasted| local(now).checked_add_signed(lasted));
    let end = end.map(|end| on_the_clock(end, zone));
    (now, end.unwrap_or_else(|| length(WEEKS, now, zone)))
}

/// The end of a sprint of this many weeks: the same time of day, also when the clock changes.
pub fn length(weeks: u8, start: DateTime<Utc>, zone: Tz) -> DateTime<Utc> {
    let local = start.with_timezone(&zone).naive_local();
    let end = local.checked_add_days(Days::new(7 * u64::from(weeks)));
    end.map_or(start, |end| on_the_clock(end, zone))
}

pub(crate) fn on_the_clock(time: NaiveDateTime, zone: Tz) -> DateTime<Utc> {
    let found = zone.from_local_datetime(&time).earliest();
    // In spring an hour is skipped. The clock shows one later then.
    let later = || {
        let later = time + TimeDelta::hours(1);
        zone.from_local_datetime(&later).earliest()
    };
    let found = found.or_else(later).map(|found| found.to_utc());
    found.unwrap_or_else(|| time.and_utc())
}

/// The statuses that count as done in a sprint: those of the last column that has any.
pub fn last_column(columns: &[Column]) -> &[String] {
    let mut all = columns.iter().rev().map(|column| &*column.statuses);
    all.find(|statuses| !statuses.is_empty())
        .unwrap_or_default()
}

/// What completing a sprint does with the work of a board in it.
#[derive(Debug, Default, PartialEq)]
pub struct Completing {
    pub done: usize,
    pub open: Vec<u64>,
    /// Finished work items with an open sub-task, which Jira doesn't want in a completed sprint.
    pub half_done: Vec<u64>,
}

/// `last` has the statuses that count as done, from [`last_column`].
pub fn completing(list: &List, last: &[String], index: &Index, names: &Names) -> Completing {
    let is_done = |item: &Facts| {
        let status = item.first("status");
        status.is_some_and(|status| last.iter().any(|it| **it == *status.id))
    };
    let is_subtask = |item: &&Facts| {
        let kind = item.first("issuetype");
        let kind = kind.and_then(|kind| names.work_type(&kind.id));
        kind.is_some_and(|kind| kind.is_subtask)
    };
    let mut found = Completing::default();
    let all = list.all.iter().chain(&list.unplaced);
    for item in all.filter_map(|id| index.item(*id)) {
        if !is_done(item) {
            found.open.push(item.id);
            continue;
        }
        found.done += 1;
        let children = index.children(item.id).iter();
        let mut subtasks = children.filter_map(|id| index.item(*id)).filter(is_subtask);
        if subtasks.any(|it| !is_done(it)) {
            found.half_done.push(item.id);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Amsterdam;

    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn next_names() {
        let next = |last: &str| next_name(Some(last), &[], "ABC");
        assert_eq!(next("Quotes 12"), "Quotes 13");
        assert_eq!(next("Sprint 9"), "Sprint 10");
        assert_eq!(next("Sprint 08"), "Sprint 09");
        assert_eq!(next("Sprint 09"), "Sprint 10");
        assert_eq!(next("2026-W52"), "2026-W53");
        assert_eq!(next(" Quotes "), "Quotes 2");
        assert_eq!(next("12"), "13");
        // Too large a number for a computer is a name like any other.
        let long = "9".repeat(30);
        assert_eq!(next(&long), format!("{long} 2"));
        assert_eq!(next(&u64::MAX.to_string()), format!("{} 2", u64::MAX));
        assert_eq!(next_name(None, &[], "ABC"), "ABC Sprint 1");
        assert_eq!(next_name(Some(" "), &[], "ABC"), "ABC Sprint 1");

        let taken = ["Sprint 10", "Sprint 11 ", "ABC Sprint 1", "Quotes 2"];
        assert_eq!(next_name(Some("Sprint 9"), &taken, "ABC"), "Sprint 12");
        assert_eq!(next_name(None, &taken, "ABC"), "ABC Sprint 2");
        assert_eq!(next_name(Some("Quotes"), &taken, "ABC"), "Quotes 3");
    }

    #[test]
    fn suggested_dates() {
        let now = time("2026-06-01T07:30:00Z");
        let sprint = |start: Option<&str>, end: Option<&str>| SprintForm {
            start: start.map(time),
            end: end.map(time),
            ..SprintForm::default()
        };
        let ends = |last: Option<SprintForm>| {
            let (start, end) = suggest(last.as_ref(), now, Amsterdam);
            assert_eq!(start, now);
            end
        };
        let start = Some("2026-05-04T09:00:00Z");
        let two_weeks = time("2026-06-15T07:30:00Z");
        assert_eq!(
            ends(Some(sprint(start, Some("2026-05-18T09:00:00Z")))),
            two_weeks
        );
        assert_eq!(
            ends(Some(sprint(start, Some("2026-05-14T09:00:00Z")))),
            time("2026-06-11T07:30:00Z")
        );
        assert_eq!(ends(None), two_weeks);
        assert_eq!(ends(Some(sprint(start, None))), two_weeks);
        assert_eq!(ends(Some(sprint(start, start))), two_weeks);
        // The last one was an hour longer, because the clock went back.
        let last = sprint(Some("2025-10-20T07:00:00Z"), Some("2025-11-03T08:00:00Z"));
        assert_eq!(ends(Some(last)), two_weeks);
    }

    #[test]
    fn two_weeks_over_a_clock_change() {
        let end = |weeks, start| length(weeks, time(start), Amsterdam);
        let start = "2026-03-20T08:00:00Z";
        assert_eq!(end(2, start), time("2026-04-03T07:00:00Z"));
        assert_eq!(end(1, start), time("2026-03-27T08:00:00Z"));
        assert_eq!(end(2, "2026-10-19T07:00:00Z"), time("2026-11-02T08:00:00Z"));
        // Half past two doesn't exist on that day.
        assert_eq!(end(1, "2026-03-22T01:30:00Z"), time("2026-03-29T01:30:00Z"));
    }

    #[test]
    fn empty_last_column_is_skipped() {
        let column = |statuses: &[&str]| Column {
            name: String::new(),
            statuses: statuses.iter().map(|it| it.to_string()).collect(),
            min: None,
            max: None,
        };
        let columns = [column(&["1"]), column(&["2", "3"]), column(&[])];
        assert_eq!(last_column(&columns), ["2", "3"]);
        assert_eq!(last_column(&columns[2..]), [""; 0]);
    }
}
