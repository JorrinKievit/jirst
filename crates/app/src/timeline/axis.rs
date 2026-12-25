//! Days as places on the screen, and the lines and names above the bars.

use chrono::{Datelike, Days, Months, NaiveDate, Weekday};
use jirst_core::timeline::Zoom;

/// A day as a number, so that one day more is one more.
pub fn number(day: NaiveDate) -> i64 {
    day.num_days_from_ce().into()
}

pub fn date(number: i64) -> NaiveDate {
    let number = i32::try_from(number).ok();
    let date = number.and_then(NaiveDate::from_num_days_from_ce_opt);
    date.unwrap_or_default()
}

/// How many pixels a day is wide.
pub fn day_width(zoom: Zoom, width: f32) -> f64 {
    match zoom {
        Zoom::Weeks => 40.,
        Zoom::Months => 12.,
        Zoom::Quarters => 4.,
        Zoom::Years => 1.,
        Zoom::Range(first, last) => {
            let days = (number(last) - number(first) + 1).max(1);
            (f64::from(width) / days as f64).max(0.02)
        }
    }
}

/// What lies between two lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Day,
    /// With its first day.
    Week(Weekday),
    Month,
    Quarter,
    Year,
}

/// The parts of the lower and the upper line above the bars.
pub fn units(day_width: f64, week_start: Weekday) -> (Unit, Unit) {
    match day_width {
        24.0.. => (Unit::Day, Unit::Month),
        6.0.. => (Unit::Week(week_start), Unit::Month),
        0.8.. => (Unit::Month, Unit::Year),
        0.25.. => (Unit::Quarter, Unit::Year),
        _ => (Unit::Year, Unit::Year),
    }
}

/// One part, from its first day up to the first day of the next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub first: i64,
    pub end: i64,
    pub name: String,
}

impl Unit {
    fn first(self, day: NaiveDate) -> NaiveDate {
        let month = |month| NaiveDate::from_ymd_opt(day.year(), month, 1).unwrap_or(day);
        match self {
            Unit::Day => day,
            Unit::Week(start) => day.week(start).checked_first_day().unwrap_or(day),
            Unit::Month => month(day.month()),
            Unit::Quarter => month(day.month0() / 3 * 3 + 1),
            Unit::Year => month(1),
        }
    }

    fn next(self, first: NaiveDate) -> Option<NaiveDate> {
        match self {
            Unit::Day => first.succ_opt(),
            Unit::Week(_) => first.checked_add_days(Days::new(7)),
            Unit::Month => first.checked_add_months(Months::new(1)),
            Unit::Quarter => first.checked_add_months(Months::new(3)),
            Unit::Year => first.checked_add_months(Months::new(12)),
        }
    }

    fn name(self, first: NaiveDate, is_upper: bool) -> String {
        let format = match self {
            Unit::Day => "%-d",
            Unit::Week(_) => "%-d %b",
            Unit::Month if is_upper => "%B %Y",
            Unit::Month => "%b",
            Unit::Quarter => return format!("Q{}", first.month0() / 3 + 1),
            Unit::Year => "%Y",
        };
        first.format(format).to_string()
    }
}

/// The parts that touch these days.
pub fn parts(unit: Unit, from: i64, to: i64, is_upper: bool) -> Vec<Part> {
    let mut all = Vec::new();
    let mut first = unit.first(date(from));
    while number(first) < to
        && let Some(next) = unit.next(first)
    {
        all.push(Part {
            first: number(first),
            end: number(next),
            name: unit.name(first, is_upper),
        });
        first = next;
    }
    all
}

/// The line for each of these, from start to end, so none lies over another one. They keep the
/// first line that has room.
pub fn lanes(all: &[(f64, f64)]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| all[*a].0.total_cmp(&all[*b].0));
    let (mut ends, mut lanes): (Vec<f64>, _) = (Vec::new(), vec![0; all.len()]);
    for at in order {
        let (start, end) = all[at];
        let lane = ends.iter().position(|until| *until <= start);
        let lane = lane.unwrap_or_else(|| {
            ends.push(0.);
            ends.len() - 1
        });
        ends[lane] = end;
        lanes[at] = lane;
    }
    lanes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i64 {
        number(text.parse().unwrap())
    }

    fn names(unit: Unit, from: &str, to: &str, is_upper: bool) -> Vec<String> {
        let parts = parts(unit, day(from), day(to), is_upper);
        parts.into_iter().map(|it| it.name).collect()
    }

    #[test]
    fn names_of_each_unit() {
        let week = Unit::Week(Weekday::Mon);
        // 1 January 2027 is a Friday.
        assert_eq!(
            names(week, "2027-01-01", "2027-01-12", false),
            ["28 Dec", "4 Jan", "11 Jan"]
        );
        let week = Unit::Week(Weekday::Sun);
        assert_eq!(
            names(week, "2027-01-01", "2027-01-04", false),
            ["27 Dec", "3 Jan"]
        );
        let months = ["December 2026", "January 2027"];
        assert_eq!(names(Unit::Month, "2026-12-31", "2027-01-02", true), months);
        assert_eq!(
            names(Unit::Quarter, "2027-03-31", "2027-04-02", false),
            ["Q1", "Q2"]
        );
        // They follow each other without a gap.
        let all = parts(Unit::Month, day("2026-11-05"), day("2027-04-01"), false);
        assert!(all.windows(2).all(|it| it[0].end == it[1].first));
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn units_of_each_zoom() {
        let of = |zoom| units(day_width(zoom, 800.), Weekday::Mon);
        assert_eq!(of(Zoom::Weeks), (Unit::Day, Unit::Month));
        assert_eq!(of(Zoom::Months), (Unit::Week(Weekday::Mon), Unit::Month));
        assert_eq!(of(Zoom::Quarters), (Unit::Month, Unit::Year));
        assert_eq!(of(Zoom::Years), (Unit::Month, Unit::Year));
        let range = |from: &str, to: &str| Zoom::Range(from.parse().unwrap(), to.parse().unwrap());
        assert_eq!(of(range("2027-01-01", "2027-01-10")).0, Unit::Day);
        assert_eq!(day_width(range("2027-01-01", "2027-01-10"), 800.), 80.);
        assert_eq!(of(range("2000-01-01", "2060-01-01")).0, Unit::Year);
        // The wrong way round is one day.
        assert_eq!(day_width(range("2027-01-10", "2027-01-01"), 800.), 800.);
    }

    #[test]
    fn overlapping_ones_get_a_line_each() {
        let all = [(0., 10.), (10., 20.), (5., 12.), (12., 30.), (11., 13.)];
        assert_eq!(lanes(&all), [0, 0, 1, 1, 2]);
        assert!(lanes(&[]).is_empty());
    }
}
