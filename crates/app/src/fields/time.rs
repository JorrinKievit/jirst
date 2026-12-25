//! An amount of time, such as an estimate. The value is in seconds.

use jirst_core::duration::{self, WorkTime};
use serde_json::{Value, json};

pub fn read(text: &str, time: &WorkTime) -> Result<Value, String> {
    let seconds = duration::read(text, time);
    let seconds = seconds.ok_or("Enter a time like 2h 30m")?;
    Ok(json!(seconds))
}

/// Nothing for no time, because Jira can't take an original estimate away and keeps 0.
pub fn write(value: &Value, time: &WorkTime) -> String {
    match value.as_f64() {
        None | Some(0.) => String::new(),
        Some(seconds) => duration::write(seconds as i64, time),
    }
}

/// What a text means, when that isn't what it says: "1,5h" is "1h 30m".
pub fn meaning(text: &str, time: &WorkTime) -> Option<String> {
    let meaning = duration::write(duration::read(text, time)?, time);
    (meaning != text.trim()).then_some(meaning)
}
