//! What all reports share. A report is a function that takes [`About`] and gives numbers.

use chrono::{DateTime, Utc, Weekday};
use chrono_tz::Tz;

use crate::{
    board::{Answer, Answers, BoardSettings},
    edits::fields::{ORIGINAL, REMAINING},
    facts::Index,
    jql::{Names, parse},
    log::{Logged, Past},
};

/// What a report counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Measure {
    Items,
    /// The id of a field with a number.
    Number(String),
    OriginalTime,
    TimeLeft,
}

/// What a report about this board can count, with what the screen calls it. The one that the
/// board uses comes first.
pub fn measures(settings: &BoardSettings, index: &Index, names: &Names) -> Vec<(Measure, String)> {
    let named = |measure: fn(String) -> Measure, field: &str| {
        (measure(field.into()), names.field_name(field).to_string())
    };
    let time = [
        named(|_| Measure::OriginalTime, ORIGINAL),
        named(|_| Measure::TimeLeft, REMAINING),
    ];
    let own = settings.estimate.as_deref().map(|field| match field {
        ORIGINAL => time[0].clone(),
        REMAINING => time[1].clone(),
        field => named(Measure::Number, field),
    });
    let mut all: Vec<_> = own.into_iter().collect();
    all.push((Measure::Items, "Work items".into()));
    // Only when someone uses it.
    for (field, one) in [ORIGINAL, REMAINING].into_iter().zip(time) {
        if index.shared(field).is_some() && !all.contains(&one) {
            all.push(one);
        }
    }
    all
}

/// The days of an account.
#[derive(Clone, Debug, PartialEq)]
pub struct Days {
    pub zone: Tz,
    /// The ones without work.
    pub off: Vec<Weekday>,
}

/// What a report looks at.
pub struct About<'a> {
    pub settings: &'a BoardSettings,
    /// From [`items_of`].
    pub items: &'a [u64],
    pub past: &'a Past,
    pub index: &'a Index,
    pub names: &'a Names,
    pub days: &'a Days,
    pub now: DateTime<Utc>,
}

/// How many work items a report can't be sure about. Every report has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// Their history isn't complete.
    pub history: usize,
    /// They are on the board, and not in the local copy.
    pub not_copied: usize,
}

impl Missing {
    /// `needs` are the fields whose history the report uses.
    pub fn of(about: &About, needs: &[Logged]) -> Missing {
        let items = about.items.iter();
        Missing {
            history: about.past.incomplete(needs),
            not_copied: items.filter(|id| about.index.item(**id).is_none()).count(),
        }
    }
}

/// The work items in the filter of a board, also those outside its columns, by id. Some may not
/// be in the local copy. Empty while only Jira can tell and hasn't yet.
pub fn items_of(
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> Vec<u64> {
    let query = settings.filter.as_deref().and_then(|jql| parse(jql).ok());
    let bound = query.and_then(|query| query.bind(names, index, now).ok());
    let mut ids: Vec<u64> = match (bound, answers.get("")) {
        (Some(bound), _) => {
            let found = index.iter().filter(|item| bound.matches(item));
            found.map(|item| item.id).collect()
        }
        (None, Some(Answer::Ids { ids, .. })) => ids.clone(),
        (None, _) => Vec::new(),
    };
    ids.sort_unstable();
    ids
}

#[cfg(test)]
mod tests;
