//! Dates as people type them, in the order of their language.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone};
use serde_json::{Value, json};

/// When someone chooses a day in the calendar and typed no time yet.
const MORNING: NaiveTime = NaiveTime::from_hms_opt(9, 0, 0).unwrap();

/// What comes first. The day is last after a year, and otherwise the year is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Day,
    Month,
    Year,
}

/// How dates are written in a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateStyle {
    order: Order,
    between: char,
}

impl DateStyle {
    pub fn of_system() -> DateStyle {
        DateStyle::of(&sys_locale::get_locale().unwrap_or_default())
    }

    /// `locale` is one such as `nl-NL`.
    // ponytail: goes by the language. The format someone set by hand in Windows needs a call of
    // its own.
    pub fn of(locale: &str) -> DateStyle {
        let mut parts = locale.split(['-', '_', '.']);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        // Between them can be a script, as in `zh-Hans-CN`. The world is `001`, and Europe `150`.
        let region = parts
            .find(|it| matches!(it.len(), 2 | 3))
            .unwrap_or_default();
        let (order, between) = match (&*language, region) {
            (_, "CA" | "SE") | ("sv" | "lt" | "ko", _) => (Order::Year, '-'),
            (_, "ZA") | ("ja" | "zh", _) => (Order::Year, '/'),
            ("hu" | "mn", _) => (Order::Year, '.'),
            (_, "US" | "PH") | ("en", "") => (Order::Month, '/'),
            ("nl" | "da", _) => (Order::Day, '-'),
            (
                "de" | "pl" | "cs" | "sk" | "ru" | "uk" | "fi" | "nb" | "nn" | "no" | "tr" | "ro"
                | "bg" | "et" | "lv" | "sl" | "hr" | "sr",
                _,
            ) => (Order::Day, '.'),
            _ => (Order::Day, '/'),
        };
        DateStyle { order, between }
    }

    pub fn write(self, date: NaiveDate) -> String {
        let order = match self.order {
            Order::Day => ["%d", "%m", "%Y"],
            Order::Month => ["%m", "%d", "%Y"],
            Order::Year => ["%Y", "%m", "%d"],
        };
        let format = order.join(&self.between.to_string());
        date.format(&format).to_string()
    }

    /// Takes any sign between the numbers, and a year of two digits. The year first works in
    /// every language.
    pub fn read(self, text: &str) -> Option<NaiveDate> {
        let parts: Vec<&str> = text.trim().split(['-', '/', '.', ' ']).collect();
        let is_number = |it: &&str| !it.is_empty() && it.bytes().all(|it| it.is_ascii_digit());
        let [a, b, c] = parts[..] else { return None };
        if !parts.iter().all(is_number) {
            return None;
        }
        let (year, month, day) = match self.order {
            _ if a.len() == 4 => (a, b, c),
            Order::Day => (c, b, a),
            Order::Month => (c, a, b),
            Order::Year => (a, b, c),
        };
        let year = match year.len() {
            2 => 2000 + year.parse::<i32>().ok()?,
            4 => year.parse().ok()?,
            _ => return None,
        };
        NaiveDate::from_ymd_opt(year, month.parse().ok()?, day.parse().ok()?)
    }

    fn example(self) -> String {
        self.write(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap_or_default())
    }

    pub fn hint(self, has_time: bool) -> String {
        let order = match self.order {
            Order::Day => ["dd", "mm", "yyyy"],
            Order::Month => ["mm", "dd", "yyyy"],
            Order::Year => ["yyyy", "mm", "dd"],
        };
        let time = if has_time { " hh:mm" } else { "" };
        order.join(&self.between.to_string()) + time
    }

    /// Never goes through a time zone, because Jira's date has none.
    pub fn date_value(self, text: &str) -> Result<Value, String> {
        match self.read(text) {
            Some(date) => Ok(json!(date.to_string())),
            None => Err(format!("Enter a date like {}", self.example())),
        }
    }

    /// The date and time in a text, and only the date when there is no time.
    pub fn parts(self, text: &str) -> (Option<NaiveDate>, Option<NaiveTime>) {
        let text = text.trim();
        if let Some(date) = self.read(text) {
            return (Some(date), None);
        }
        // "2:30 pm" has a space in it too.
        for (at, _) in text.match_indices(' ') {
            if let (Some(date), Some(time)) = (self.read(&text[..at]), clock(&text[at..])) {
                return (Some(date), Some(time));
            }
        }
        (None, None)
    }

    pub fn time_value(self, text: &str) -> Result<Value, String> {
        let (Some(date), Some(time)) = self.parts(text) else {
            let example = self.example();
            return Err(format!("Enter a date and time like {example} 14:30"));
        };
        let time = Local.from_local_datetime(&date.and_time(time)).earliest();
        let time = time.ok_or("The clock skips this time. Enter another")?;
        // Jira takes no colon in the time zone.
        let time = time.to_rfc3339_opts(SecondsFormat::Millis, false);
        let (rest, minutes) = time.rsplit_once(':').unwrap_or((&time, ""));
        Ok(json!(format!("{rest}{minutes}")))
    }

    pub fn write_time(self, time: NaiveDateTime) -> String {
        format!("{} {}", self.write(time.date()), time.format("%H:%M"))
    }

    /// The text for a value of Jira.
    pub fn show(self, value: &Value, has_time: bool) -> String {
        let text = value.as_str().unwrap_or_default();
        if !has_time {
            let date = text.get(..10).and_then(|it| it.parse().ok());
            return date.map(|it| self.write(it)).unwrap_or_default();
        }
        let time = DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z")
            .or_else(|_| DateTime::parse_from_rfc3339(text));
        let time = time.map(|it| it.with_timezone(&Local).naive_local());
        time.map(|it| self.write_time(it)).unwrap_or_default()
    }

    /// The text after a day is chosen in the calendar. The time stays.
    pub fn with_day(self, text: &str, day: NaiveDate, has_time: bool) -> String {
        match has_time {
            true => {
                let time = self.parts(text).1.unwrap_or(MORNING);
                self.write_time(day.and_time(time))
            }
            false => self.write(day),
        }
    }
}

/// Such as "14:30" and "2:30 pm".
fn clock(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_ascii_lowercase();
    let half = ["am", "pm"].into_iter().find(|it| text.ends_with(it));
    let digits = half.map_or(&*text, |half| text.trim_end_matches(half).trim_end());
    let (hour, minute) = digits.split_once(':')?;
    if minute.len() != 2 {
        return None;
    }
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match half {
        None => hour,
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some("am") => hour % 12,
        Some(_) => hour % 12 + 12,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}
