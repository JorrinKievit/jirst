//! Dates in JQL: `2026-12-24`, `-4w 2d` and `startOfDay(-1)`. `None` is for whatever Jira has
//! to look at, also when a time doesn't exist or comes twice because the clock changes.

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveDateTime, TimeDelta, Utc, Weekday};
use chrono_tz::Tz;

pub(crate) struct Clock {
    pub now: DateTime<Utc>,
    pub zone: Tz,
    pub week_start: Option<Weekday>,
}

/// A moment in a query, and whether it was written with a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Moment {
    pub at: DateTime<Utc>,
    pub timed: bool,
}

impl Clock {
    pub fn day(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&self.zone).date_naive()
    }

    pub fn written(&self, text: &str) -> Option<Moment> {
        self.read(text).filter(|moment| sane(moment.at))
    }

    fn read(&self, text: &str) -> Option<Moment> {
        if let Some(at) = self.relative(text) {
            return Some(Moment { at, timed: false });
        }
        let (date, time) = match text.split_once(' ') {
            Some((date, time)) => (date, Some(time)),
            None => (text, None),
        };
        let separator = if date.contains('/') { '/' } else { '-' };
        let mut parts = date.split(separator);
        let year = digits(parts.next()?, 4..=4)?;
        let month = digits(parts.next()?, 1..=2)?;
        let day = digits(parts.next()?, 1..=2)?;
        if parts.next().is_some() {
            return None;
        }
        let (hour, minute) = match time {
            None => (0, 0),
            Some(time) => {
                let (hour, minute) = time.split_once(':')?;
                (digits(hour, 1..=2)?, digits(minute, 1..=2)?)
            }
        };
        let date = NaiveDate::from_ymd_opt(year as i32, month, day)?;
        let at = self.utc(date.and_hms_opt(hour, minute, 0)?)?;
        let timed = time.is_some();
        Some(Moment { at, timed })
    }

    /// Such as `-4w 2d`: exactly that long ago, whatever the clock did in between.
    fn relative(&self, text: &str) -> Option<DateTime<Utc>> {
        let (back, parts) = match text.strip_prefix('-') {
            Some(parts) => (true, parts),
            None => (false, text),
        };
        let mut seconds: i64 = 0;
        for part in parts.split(' ') {
            let (count, unit) = part.split_at_checked(part.len().checked_sub(1)?)?;
            let unit = match unit {
                "w" => 7 * 24 * 3600,
                "d" => 24 * 3600,
                "h" => 3600,
                "m" => 60,
                _ => return None,
            };
            let count = i64::from(digits(count, 1..=9)?);
            seconds = seconds.checked_add(count.checked_mul(unit)?)?;
        }
        let distance = TimeDelta::try_seconds(if back { -seconds } else { seconds })?;
        self.now.checked_add_signed(distance)
    }

    /// `now()`, and `startOf...` and `endOf...` for a day, week, month and year.
    pub fn function(&self, name: &str, args: &[String]) -> Option<DateTime<Utc>> {
        self.call(name, args).filter(|at| sane(*at))
    }

    fn call(&self, name: &str, args: &[String]) -> Option<DateTime<Utc>> {
        let name = name.to_ascii_lowercase();
        if name == "now" {
            return args.is_empty().then_some(self.now);
        }
        let (end, period) = match name.strip_prefix("startof") {
            Some(period) => (false, period),
            None => (true, name.strip_prefix("endof")?),
        };
        let today = self.day(self.now);
        let first = today.with_day(1)?;
        let (start, next, own_unit) = match period {
            "day" => (today, today.succ_opt()?, 'd'),
            "week" => {
                let start = today.week(self.week_start?).checked_first_day()?;
                (start, start.checked_add_days(Days::new(7))?, 'w')
            }
            "month" => (first, first.checked_add_months(Months::new(1))?, 'M'),
            "year" => {
                let first = first.with_month(1)?;
                (first, first.checked_add_months(Months::new(12))?, 'y')
            }
            _ => return None,
        };
        let edge = match end {
            false => start.and_hms_opt(0, 0, 0)?,
            true => next.and_hms_opt(0, 0, 0)? - TimeDelta::milliseconds(1),
        };
        let (count, unit) = match args {
            [] => (0, own_unit),
            [arg] => increment(arg, own_unit)?,
            _ => return None,
        };
        let size = count.unsigned_abs();
        let months = |each: u32| {
            let months = Months::new(size.checked_mul(each)?);
            match count < 0 {
                true => edge.checked_sub_months(months),
                false => edge.checked_add_months(months),
            }
        };
        let days = |each: u64| {
            let days = Days::new(u64::from(size) * each);
            match count < 0 {
                true => edge.checked_sub_days(days),
                false => edge.checked_add_days(days),
            }
        };
        let exact = |distance: Option<TimeDelta>| self.utc(edge)?.checked_add_signed(distance?);
        let moved = match unit {
            'h' => return exact(TimeDelta::try_hours(count.into())),
            'm' => return exact(TimeDelta::try_minutes(count.into())),
            'd' => days(1)?,
            'w' => days(7)?,
            'M' => months(1)?,
            _ => months(12)?,
        };
        // From the end of a short month to a longer one: we haven't seen what Jira does.
        let last_day = moved.date().succ_opt()?.day() == 1;
        if end && period == "month" && unit == 'M' && !last_day {
            return None;
        }
        self.utc(moved)
    }

    pub fn utc(&self, local: NaiveDateTime) -> Option<DateTime<Utc>> {
        let at = local.and_local_timezone(self.zone).single()?;
        Some(at.to_utc())
    }
}

/// Jira doesn't know the year 0, and at the end of what chrono can hold, a time zone crashes it.
fn sane(at: DateTime<Utc>) -> bool {
    (1..=9999).contains(&at.year())
}

/// Such as `-1`, `+20h` or `1M`. Here `M` is months and `m` is minutes.
pub(crate) fn increment(text: &str, own_unit: char) -> Option<(i32, char)> {
    let (count, unit) = match text.chars().last()? {
        unit @ ('y' | 'M' | 'w' | 'd' | 'h' | 'm') => (&text[..text.len() - 1], unit),
        _ => (text, own_unit),
    };
    let (back, count) = match count.strip_prefix('-') {
        Some(count) => (true, count),
        None => (false, count.strip_prefix('+').unwrap_or(count)),
    };
    let count = digits(count, 1..=9)? as i32;
    Some((if back { -count } else { count }, unit))
}

/// Only digits, because `parse` also takes a sign.
fn digits(text: &str, length: std::ops::RangeInclusive<usize>) -> Option<u32> {
    let right = length.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    right.then(|| text.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(now: &str) -> Clock {
        Clock {
            now: now.parse().unwrap(),
            zone: chrono_tz::Europe::Amsterdam,
            week_start: Some(Weekday::Mon),
        }
    }

    fn function(now: &str, name: &str, args: &[&str]) -> Option<String> {
        let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
        let at = clock(now).function(name, &args)?;
        Some(at.format("%Y-%m-%dT%H:%M:%S%.3f").to_string())
    }

    #[test]
    fn days_in_the_accounts_time_zone() {
        let of = |now: &str, name: &str, args: &[&str]| function(now, name, args).unwrap();
        let late = "2026-12-24T23:30:00Z";
        assert_eq!(of(late, "startOfDay", &[]), "2026-12-24T23:00:00.000");
        assert_eq!(of(late, "endOfDay", &[]), "2026-12-25T22:59:59.999");
        // The clock goes forward on 28 March, and back on 25 October.
        for (now, start, end) in [
            (
                "2027-03-28T12:00:00Z",
                "2027-03-27T23:00:00.000",
                "2027-03-28T21:59:59.999",
            ),
            (
                "2026-10-25T12:00:00Z",
                "2026-10-24T22:00:00.000",
                "2026-10-25T22:59:59.999",
            ),
        ] {
            assert_eq!(of(now, "startOfDay", &[]), start);
            assert_eq!(of(now, "endOfDay", &[]), end);
            // A day back is a day on the calendar, and 24 hours back are 24 hours.
            let next = clock(now).now + TimeDelta::days(1);
            let next = next.to_rfc3339();
            assert_eq!(of(&next, "startOfDay", &["-1d"]), start);
            assert_ne!(of(&next, "startOfDay", &["-24h"]), start);
        }
    }

    #[test]
    fn weeks_start_when_the_site_says() {
        let mut clock = clock("2026-12-24T12:00:00Z");
        let start = |clock: &Clock| Some(clock.day(clock.function("startOfWeek", &[])?).day());
        assert_eq!(start(&clock), Some(21));
        clock.week_start = Some(Weekday::Sun);
        assert_eq!(start(&clock), Some(20));
        clock.week_start = None;
        assert_eq!(start(&clock), None);
        assert!(clock.function("endOfWeek", &[]).is_none());
    }

    #[test]
    fn a_time_that_isnt_there_goes_to_jira() {
        let clock = clock("2026-12-24T12:00:00Z");
        assert!(clock.written("2027-03-28 02:30").is_none());
        assert!(clock.written("2026-10-25 02:30").is_none());
        assert!(clock.written("2026-10-25 03:30").is_some());
    }

    #[test]
    fn end_of_a_longer_month_goes_to_jira() {
        let november = "2026-11-10T12:00:00Z";
        assert!(function(november, "endOfMonth", &["1"]).is_none());
        assert_eq!(
            function(november, "endOfMonth", &["3"]).unwrap(),
            "2027-02-28T22:59:59.999"
        );
        assert!(function(november, "endOfMonth", &["-1d"]).is_some());
    }

    #[test]
    fn huge_numbers_dont_crash() {
        let clock = clock("2026-12-24T12:00:00Z");
        for text in [
            "999999999w",
            "-999999999w 999999999w 1h",
            "9999999999d",
            "13572203w 5920m",
            "-13572203w 5920m",
            "0000-01-01",
        ] {
            assert!(clock.written(text).is_none(), "{text}");
        }
        assert!(clock.written("9999-12-30").is_some());
        assert!(clock.function("startOfYear", &["-2025".into()]).is_none());
        assert!(clock.function("startOfYear", &["-2024".into()]).is_some());
        for unit in ["y", "M", "w", "d", "h", "m", ""] {
            for name in ["startOfDay", "endOfMonth", "endOfYear"] {
                for count in [999_999_999, 13_572_203, 95_005_426, 260_000] {
                    for sign in ["", "-", "+"] {
                        let at = clock.function(name, &[format!("{sign}{count}{unit}")]);
                        let _ = at.map(|at| clock.day(at));
                    }
                }
            }
        }
        for text in [
            "",
            "-",
            " ",
            "é",
            "1é",
            "-1",
            "d",
            "1d ",
            "2026-é-1",
            "--1d",
            "-+1d",
        ] {
            assert!(clock.written(text).is_none(), "{text}");
        }
        for arg in ["", "-", "é", "+-1", "1é", "1d 1h", "1D", " 1"] {
            assert!(
                clock.function("startOfDay", &[arg.into()]).is_none(),
                "{arg}"
            );
        }
    }
}
