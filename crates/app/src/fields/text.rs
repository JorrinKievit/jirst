//! What is typed on one line: a text, an address or a number.

use jirst_core::ask::FieldKind;
use serde_json::{Value, json};

use crate::editor::popup::address;

/// Jira takes no longer text in a field of one line.
pub const LONGEST: usize = 255;

/// The value in a text that isn't empty, or what is wrong with it.
pub fn read(kind: &FieldKind, text: &str) -> Result<Value, String> {
    match kind {
        FieldKind::Number => match number(text) {
            Some(number) => Ok(json!(number)),
            None => Err("Enter a number".into()),
        },
        FieldKind::Url => match address(text) {
            Some(url) => Ok(json!(url)),
            None => Err("Enter a web address, like https://example.com".into()),
        },
        _ if text.chars().count() > LONGEST => Err(format!("Use at most {LONGEST} characters")),
        _ => Ok(json!(text)),
    }
}

pub fn write(value: &Value) -> String {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or_default().to_string(),
        value => value.as_str().unwrap_or_default().into(),
    }
}

/// A number as people here write it too, with a comma. In "1,000" it can mean two things.
pub fn number(text: &str) -> Option<f64> {
    let after = text.trim().split_once(',').map(|(_, after)| after);
    if after.is_some_and(|it| it.len() == 3) {
        return None;
    }
    let number: f64 = text.trim().replace(',', ".").parse().ok()?;
    number.is_finite().then_some(number)
}
