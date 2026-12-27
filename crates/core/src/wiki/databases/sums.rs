//! What stands below a column.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Field, Kind, Value, tidy};

/// Decimals of an average in a field that doesn't say how many it wants.
const DECIMALS: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SumKind {
    Count,
    Unique,
    Empty,
    PercentEmpty,
    Sum,
    Average,
    Smallest,
    Largest,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Total {
    Number(f64),
    /// There is nothing to work it out from, such as an average of no numbers.
    Nothing,
    /// It depends on values that Jirst can't see.
    Unknown,
}

impl SumKind {
    pub fn all(kind: &Kind) -> &'static [SumKind] {
        use SumKind::*;
        match kind {
            Kind::Number => &[
                Count,
                Unique,
                Empty,
                PercentEmpty,
                Sum,
                Average,
                Smallest,
                Largest,
            ],
            // Nothing is known of what these find.
            Kind::EntryDetails | Kind::Backlinks | Kind::PageDetails | Kind::PageLabels => &[],
            Kind::PageStatus | Kind::WorkItemDetails | Kind::Unknown(_) => &[],
            _ => &[Count, Unique, Empty, PercentEmpty],
        }
    }

    /// Whether the result is a number of the field, such as an amount, and not a count.
    pub fn is_of_field(self) -> bool {
        use SumKind::*;
        matches!(self, Sum | Average | Smallest | Largest)
    }
}

impl Total {
    /// `None` when there is nothing to say.
    pub fn text(self, kind: SumKind, field: &Field) -> Option<String> {
        match self {
            Total::Nothing => None,
            Total::Unknown => Some("Unknown".into()),
            Total::Number(number) if kind == SumKind::PercentEmpty => {
                Some(format!("{}%", rounded(number, 1)))
            }
            Total::Number(number)
                if kind == SumKind::Average && field.format.decimals.is_none() =>
            {
                // A percentage is a hundredth.
                let decimals = DECIMALS + 2 * i32::from(field.format.is_percent);
                Some(field.number(rounded(number, decimals)))
            }
            Total::Number(number) if kind.is_of_field() => Some(field.number(number)),
            Total::Number(number) => Some(number.to_string()),
        }
    }
}

/// Never to nothing or to everything when it isn't.
fn rounded(number: f64, decimals: i32) -> f64 {
    let by = 10f64.powi(decimals);
    let round = tidy((number * by).round() / by);
    match round == 0.0 || round == 100.0 || !round.is_finite() {
        true => number,
        false => round,
    }
}

pub fn sum<'a>(kind: SumKind, values: impl IntoIterator<Item = &'a Value>) -> Total {
    let (mut count, mut empty) = (0usize, 0usize);
    let mut different = HashSet::new();
    let mut numbers = Vec::new();
    for value in values {
        match value {
            Value::Hidden => return Total::Unknown,
            Value::Empty => {
                empty += 1;
                continue;
            }
            Value::Number { value, .. } => numbers.push(*value),
            _ if kind.is_of_field() => return Total::Unknown,
            _ => {}
        }
        count += 1;
        if kind == SumKind::Unique {
            different.insert(same(value));
        }
    }
    let all = count + empty;
    let number = match kind {
        SumKind::Count => count as f64,
        SumKind::Unique => different.len() as f64,
        SumKind::Empty => empty as f64,
        SumKind::PercentEmpty if all == 0 => return Total::Nothing,
        SumKind::PercentEmpty => empty as f64 * 100.0 / all as f64,
        SumKind::Sum => added(&numbers),
        _ if numbers.is_empty() => return Total::Nothing,
        SumKind::Average => added(&numbers) / numbers.len() as f64,
        SumKind::Smallest => numbers.iter().copied().fold(f64::INFINITY, f64::min),
        SumKind::Largest => numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    };
    match number.is_finite() {
        true => Total::Number(number),
        false => Total::Unknown,
    }
}

/// Adds without the small mistakes that pile up over thousands of amounts (Neumaier).
fn added(numbers: &[f64]) -> f64 {
    let (mut sum, mut lost) = (0.0f64, 0.0);
    for number in numbers {
        let next = sum + number;
        lost += match sum.abs() >= number.abs() {
            true => (sum - next) + number,
            false => (number - next) + sum,
        };
        sum = next;
    }
    tidy(sum + lost)
}

/// The same text for values that are the same to people. The order of tags doesn't count.
fn same(value: &Value) -> String {
    let sorted = |mut all: Vec<String>| {
        all.sort_unstable();
        format!("{all:?}")
    };
    match value {
        Value::Text { plain, rich } if plain.is_empty() => format!("{rich:?}"),
        Value::Text { plain, .. } => plain.clone(),
        // Adding makes one of 0 and -0.
        Value::Number { value, .. } => (value + 0.0).to_string(),
        Value::Time(time) => time.to_utc().to_string(),
        Value::Tags(tags) => sorted(tags.iter().map(|it| it.id.clone()).collect()),
        Value::Links(links) => sorted(links.iter().map(|it| it.url.clone()).collect()),
        Value::Refs(refs) => sorted(refs.iter().map(|it| format!("{it:?}")).collect()),
        other => format!("{other:?}"),
    }
}
