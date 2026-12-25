//! Time as people write it in Jira, such as `2d 4h 30m`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Minute,
    Hour,
    Day,
    Week,
}

/// How long a day and a week of work are on a site.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkTime {
    pub hours_per_day: f64,
    pub days_per_week: f64,
    /// Of a number without one.
    pub unit: Unit,
}

impl Default for WorkTime {
    fn default() -> WorkTime {
        WorkTime {
            hours_per_day: 8.0,
            days_per_week: 5.0,
            unit: Unit::Minute,
        }
    }
}

const UNITS: [(char, Unit); 4] = [
    ('w', Unit::Week),
    ('d', Unit::Day),
    ('h', Unit::Hour),
    ('m', Unit::Minute),
];
/// Thousands of years, and far below what a number can hold.
const MOST_MINUTES: f64 = 1e10;

impl WorkTime {
    /// Reads the settings of a site as Jira gives them.
    pub(crate) fn of(configuration: &Value) -> Option<WorkTime> {
        let time = &configuration["timeTrackingConfiguration"];
        Some(WorkTime {
            hours_per_day: time["workingHoursPerDay"].as_f64()?,
            days_per_week: time["workingDaysPerWeek"].as_f64()?,
            unit: match time["defaultUnit"].as_str()? {
                "minute" => Unit::Minute,
                "hour" => Unit::Hour,
                "day" => Unit::Day,
                "week" => Unit::Week,
                _ => return None,
            },
        })
    }

    fn minutes(&self, unit: Unit) -> f64 {
        match unit {
            Unit::Minute => 1.0,
            Unit::Hour => 60.0,
            Unit::Day => 60.0 * self.hours_per_day,
            Unit::Week => 60.0 * self.hours_per_day * self.days_per_week,
        }
    }
}

/// The seconds in a text, in whole minutes because Jira keeps no less. Takes a point and a comma
/// as decimal sign, whatever the language. `None` for anything that isn't a time.
pub fn read(text: &str, time: &WorkTime) -> Option<i64> {
    let text = text.trim().to_lowercase();
    if let Some(number) = number(&text) {
        return seconds(number * time.minutes(time.unit));
    }
    let mut seen = Vec::new();
    let mut minutes = 0.0;
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let at = rest.find(|c: char| c.is_alphabetic())?;
        let letter = rest[at..].chars().next()?;
        let (_, unit) = UNITS.into_iter().find(|(name, _)| *name == letter)?;
        if seen.contains(&letter) {
            return None;
        }
        seen.push(letter);
        minutes += number(rest[..at].trim_end())? * time.minutes(unit);
        rest = rest[at + letter.len_utf8()..].trim_start();
    }
    (!seen.is_empty()).then(|| seconds(minutes))?
}

fn number(text: &str) -> Option<f64> {
    let is_number = text.starts_with(|c: char| c.is_ascii_digit())
        && text.ends_with(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',');
    is_number.then(|| text.replace(',', ".").parse().ok())?
}

fn seconds(minutes: f64) -> Option<i64> {
    (minutes < MOST_MINUTES).then(|| minutes.round() as i64 * 60)
}

/// The shortest text for this many seconds, in whole minutes.
pub fn write(seconds: i64, time: &WorkTime) -> String {
    let mut left = (seconds + 30) / 60;
    let mut parts = Vec::new();
    for (letter, unit) in UNITS {
        let size = time.minutes(unit).round() as i64;
        if size > 0 && left >= size {
            parts.push(format!("{}{letter}", left / size));
            left %= size;
        }
    }
    match parts.is_empty() {
        true => "0m".into(),
        false => parts.join(" "),
    }
}

/// In hours and minutes only, which means the same on every site.
pub(crate) fn in_hours(seconds: i64) -> String {
    let time = WorkTime {
        hours_per_day: f64::INFINITY,
        ..WorkTime::default()
    };
    write(seconds, &time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let time = |hours_per_day| WorkTime {
            hours_per_day,
            ..WorkTime::default()
        };
        let (eight, less) = (time(8.0), time(7.5));
        const HOUR: i64 = 3600;
        for (text, in_eight, in_less) in [
            ("2d 4h 30m", 20 * HOUR + HOUR / 2, 19 * HOUR + HOUR / 2),
            ("1w", 40 * HOUR, 37 * HOUR + HOUR / 2),
            ("1h 30m", 5400, 5400),
        ] {
            assert_eq!(read(text, &eight), Some(in_eight), "{text}");
            assert_eq!(read(text, &less), Some(in_less), "{text}");
            assert_eq!(write(in_eight, &eight), text);
            assert_eq!(write(in_less, &less), text);
        }
        for (text, seconds) in [
            ("1.5h", 5400),
            ("1,5h", 5400),
            (" 1H30m ", 5400),
            ("90", 5400),
            ("0", 0),
            ("1.333h", 80 * 60),
        ] {
            assert_eq!(read(text, &eight), Some(seconds), "{text}");
        }
        let hours = WorkTime {
            unit: Unit::Hour,
            ..eight
        };
        assert_eq!(read("90", &hours), Some(90 * HOUR));
        for text in [
            "soon",
            "-1h",
            "1h 1h",
            "",
            " ",
            "h",
            "1h 30",
            "1x",
            "1.2.3h",
            "1e5h",
            "inf",
            "é1h",
            "99999999999999999999w",
        ] {
            assert_eq!(read(text, &eight), None, "{text}");
        }
        assert_eq!(write(0, &eight), "0m");
        assert_eq!(in_hours(20 * HOUR + 60), "20h 1m");
        // A site can have anything in its settings.
        assert_eq!(write(HOUR, &time(0.0)), "1h");
    }
}
