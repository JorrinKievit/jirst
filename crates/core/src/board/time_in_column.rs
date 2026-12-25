//! How long a card is in its column, from the status changes of its work item.

use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};

use super::Column;
use crate::edits::{Change, Edit};

/// How many days each next dot stands for, as in Jira.
const DOTS: [u16; 7] = [1, 2, 3, 5, 8, 12, 20];

/// A move from one status to another. Both are ids.
#[derive(Clone, PartialEq, Eq)]
pub struct StatusChange {
    pub at: DateTime<Utc>,
    pub from: String,
    pub to: String,
}

impl fmt::Debug for StatusChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} to {} at {}", self.from, self.to, self.at)
    }
}

/// What the local copy has about the statuses of one work item.
pub(crate) struct History {
    pub changes: Vec<StatusChange>,
    /// The one it ends in. When the work item has another one now, something is missing here.
    pub status: Option<String>,
}

impl History {
    /// Adds a move that Jira doesn't have. Not when it is here already, because we don't know at
    /// once that it arrived.
    pub fn add_move(&mut self, edit: &Edit) {
        let Change::Status { from, to, .. } = &edit.change else {
            return;
        };
        // When it doesn't start where this ends, the status it ends in stays wrong.
        if !edit.is_refused() && self.status.as_ref() == Some(&from.id) {
            self.changes.push(StatusChange {
                at: edit.made,
                from: from.id.clone(),
                to: to.id.clone(),
            });
            self.status = Some(to.id.clone());
        }
    }
}

/// How many dots a card shows for this many days.
pub fn dots(days: u16) -> u8 {
    DOTS.iter().filter(|least| days >= **least).count() as u8
}

/// The whole days that a work item was in this column, all its stays together. `changes` are all
/// of its status changes, the oldest first. Without any, it is there since it was created.
pub fn days_in_column(
    created: DateTime<Utc>,
    changes: &[StatusChange],
    column: &Column,
    now: DateTime<Utc>,
) -> u16 {
    let has = |status: &String| column.statuses.contains(status);
    let mut since = created;
    let mut total = TimeDelta::zero();
    for change in changes {
        if has(&change.from) {
            total += (change.at - since).max(TimeDelta::zero());
        }
        since = change.at;
    }
    if changes.last().is_none_or(|last| has(&last.to)) {
        total += (now - since).max(TimeDelta::zero());
    }
    total.num_days().try_into().unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(time).unwrap().to_utc()
    }

    fn change(time: &str, from: &str, to: &str) -> StatusChange {
        let (from, to) = (from.into(), to.into());
        StatusChange {
            at: at(time),
            from,
            to,
        }
    }

    fn column(statuses: &[&str]) -> Column {
        Column {
            name: "Doing".into(),
            statuses: statuses.iter().map(|id| id.to_string()).collect(),
            min: None,
            max: None,
        }
    }

    #[test]
    fn days_add_up() {
        let created = at("2026-10-01T09:00:00Z");
        // Jira's own example: two days, away, and one day back.
        let changes = [
            change("2026-10-05T09:00:00Z", "1", "2"),
            change("2026-10-07T09:00:00Z", "2", "3"),
            change("2026-10-09T09:00:00Z", "3", "2"),
        ];
        let now = at("2026-10-10T09:00:00Z");
        let days = |statuses: &[&str]| days_in_column(created, &changes, &column(statuses), now);
        assert_eq!(days(&["2"]), 3);
        assert_eq!(days(&["2", "3"]), 5);
        // From before its first change.
        assert_eq!((days(&["1"]), days(&["3"]), days(&["9"])), (4, 2, 0));
        assert_eq!(days_in_column(created, &[], &column(&["1"]), now), 9);

        // The clock goes back an hour in this night, so the same time next day is 25 hours.
        let changes = [change("2026-10-24T12:00:00+02:00", "1", "2")];
        let days = |now| days_in_column(created, &changes, &column(&["2"]), at(now));
        assert_eq!(days("2026-10-25T10:30:00+01:00"), 0);
        assert_eq!(days("2026-10-25T12:00:00+01:00"), 1);
        // A clock that is behind.
        assert_eq!(days("2026-10-20T12:00:00Z"), 0);
    }

    #[test]
    fn dots_like_jira() {
        let expected = [
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 3),
            (5, 4),
            (8, 5),
            (12, 6),
            (19, 6),
            (20, 7),
            (900, 7),
        ];
        for (days, count) in expected {
            assert_eq!(dots(days), count, "{days}");
        }
    }
}
