//! Matching and sorting. Every name, date and function was looked up in `bind`.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, Utc};

use crate::facts::{Fact, Facts, Index};

/// A query that is ready to run on the local copy it was bound to. Bind it again after the work
/// items or the names changed, or when "now" is a while ago.
pub struct Bound {
    pub(super) condition: Condition,
    /// The most important first, with whether it goes down.
    pub(super) order: Vec<(SortBy, bool)>,
}

pub(super) enum Condition {
    All(Vec<Condition>),
    Any(Vec<Condition>),
    /// Matches everything the other doesn't, also when a field is empty.
    Without(Box<Condition>),
    /// One of these ids is in the field. `not` finds filled fields without any of them.
    Has {
        field: Arc<str>,
        ids: HashSet<Arc<str>>,
        or_empty: bool,
        not: bool,
    },
    /// Never matches an empty field.
    Compare {
        field: Arc<str>,
        by: Comparison,
        with: Point,
    },
    Item {
        ids: HashSet<u64>,
        not: bool,
    },
    Key {
        space: Box<str>,
        by: Comparison,
        number: u64,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Comparison {
    Equal,
    NotEqual,
    Less,
    More,
    AtMost,
    AtLeast,
}

impl Comparison {
    pub fn accepts(self, order: Ordering) -> bool {
        match self {
            Comparison::Equal => order.is_eq(),
            Comparison::NotEqual => order.is_ne(),
            Comparison::Less => order.is_lt(),
            Comparison::More => order.is_gt(),
            Comparison::AtMost => order.is_le(),
            Comparison::AtLeast => order.is_ge(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Point {
    Number(f64),
    Time(DateTime<Utc>),
    Day(NaiveDate),
}

pub(super) enum SortBy {
    /// A time, day or text.
    Value(Arc<str>),
    /// The place of the first item in the field, by its id.
    Place(Arc<str>, HashMap<Arc<str>, i64>),
    Key,
    /// Sub-tasks come after their parent.
    Rank {
        field: Arc<str>,
        subtask_types: HashSet<Arc<str>>,
    },
}

/// Empty comes last going up, and first going down.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortKey<'a> {
    Number(i64),
    Text(String),
    Key(&'a str, u64),
    /// The rank of the card it belongs to, whether it is a sub-task, and its own rank.
    Rank(&'a str, bool, Option<&'a str>),
    Empty,
}

impl Bound {
    pub fn matches(&self, item: &Facts) -> bool {
        self.condition.matches(item)
    }

    /// The ids of the custom fields that decide what it matches. Jira can find values in these
    /// that its API doesn't show.
    pub fn custom_fields(&self) -> HashSet<Arc<str>> {
        let mut fields = HashSet::new();
        self.condition.custom_fields(&mut fields);
        fields
    }

    /// In Jira's order. Equal ones go from the highest key to the lowest.
    pub fn sort(&self, items: &mut Vec<&Facts>, index: &Index) {
        let keys = |item| self.order.iter().map(move |(by, _)| by.key(item, index));
        let mut sorted: Vec<_> = items
            .drain(..)
            .map(|item| (keys(item).collect::<Vec<_>>(), split_key(&item.key), item))
            .collect();
        sorted.sort_unstable_by(|(a, a_key, _), (b, b_key, _)| {
            let mut fields = a.iter().zip(b).zip(&self.order);
            let first = fields.find_map(|((a, b), (_, down))| {
                let order = if *down { b.cmp(a) } else { a.cmp(b) };
                order.is_ne().then_some(order)
            });
            first.unwrap_or_else(|| b_key.cmp(a_key))
        });
        items.extend(sorted.into_iter().map(|(_, _, item)| item));
    }
}

impl Condition {
    fn matches(&self, item: &Facts) -> bool {
        match self {
            Condition::All(parts) => parts.iter().all(|part| part.matches(item)),
            Condition::Any(parts) => parts.iter().any(|part| part.matches(item)),
            Condition::Without(part) => !part.matches(item),
            Condition::Has {
                field,
                ids,
                or_empty,
                not,
            } => match item.get(field) {
                None => *or_empty && !not,
                Some(Fact::Items(items)) => items.iter().any(|it| ids.contains(&it.id)) != *not,
                Some(_) => *not,
            },
            Condition::Compare { field, by, with } => {
                let order = match (item.get(field), with) {
                    (Some(Fact::Number(a)), Point::Number(b)) => a.partial_cmp(b),
                    (Some(Fact::Time(a)), Point::Time(b)) => Some(a.cmp(b)),
                    (Some(Fact::Date(a)), Point::Day(b)) => Some(a.cmp(b)),
                    _ => None,
                };
                order.is_some_and(|order| by.accepts(order))
            }
            Condition::Item { ids, not } => ids.contains(&item.id) != *not,
            Condition::Key { space, by, number } => {
                let (its_space, its_number) = split_key(&item.key);
                its_space == &**space && by.accepts(its_number.cmp(number))
            }
        }
    }
}

impl Condition {
    fn custom_fields(&self, found: &mut HashSet<Arc<str>>) {
        match self {
            Condition::All(parts) | Condition::Any(parts) => {
                parts.iter().for_each(|part| part.custom_fields(found));
            }
            Condition::Without(part) => part.custom_fields(found),
            Condition::Has { field, .. } | Condition::Compare { field, .. } => {
                if field.starts_with("customfield_") {
                    found.insert(field.clone());
                }
            }
            Condition::Item { .. } | Condition::Key { .. } => {}
        }
    }
}

impl SortBy {
    fn key<'a>(&self, item: &'a Facts, index: &'a Index) -> SortKey<'a> {
        let key = match self {
            SortBy::Value(field) => item.get(field).and_then(|fact| match fact {
                Fact::Time(time) => Some(SortKey::Number(time.timestamp_millis())),
                Fact::Date(day) => Some(SortKey::Number(day.to_epoch_days().into())),
                Fact::Text(text) => Some(SortKey::Text(text.trim_start().to_lowercase())),
                _ => None,
            }),
            SortBy::Place(field, places) => {
                let place = item.first(field).and_then(|first| places.get(&first.id));
                place.map(|place| SortKey::Number(*place))
            }
            SortBy::Key => {
                let (space, number) = split_key(&item.key);
                Some(SortKey::Key(space, number))
            }
            SortBy::Rank {
                field,
                subtask_types,
            } => {
                let rank = |item: &'a Facts| match item.get(field) {
                    Some(Fact::Text(rank)) => Some(&**rank),
                    _ => None,
                };
                let kind = item.first("issuetype");
                let is_subtask = kind.is_some_and(|kind| subtask_types.contains(&kind.id));
                // A parent that isn't copied yet leaves a sub-task in its own place.
                let parent = is_subtask.then(|| item.first("parent")?.id.parse().ok());
                let parent = parent.flatten().and_then(|id| index.item(id));
                let card = rank(parent.unwrap_or(item));
                card.map(|card| SortKey::Rank(card, parent.is_some(), rank(item)))
            }
        };
        key.unwrap_or(SortKey::Empty)
    }
}

/// `AB-12` as `AB` and 12, so 9 comes before 12.
pub(crate) fn split_key(key: &str) -> (&str, u64) {
    let (space, number) = key.rsplit_once('-').unwrap_or((key, ""));
    (space, number.parse().unwrap_or(0))
}
