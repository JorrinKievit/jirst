//! Logged time: how an entry looks before Jira has it, and what it does to the totals.

use chrono::{DateTime, FixedOffset};
use serde_json::{Value, json};

use super::{Change, Edit, Left, OWN, Person, TimeEntry, fields, jira_time};
use crate::{adf, duration, duration::WorkTime, facts, model::WorkItem};

impl TimeEntry {
    /// As Jira gives an entry.
    pub fn json(&self) -> Value {
        let mut entry = json!({
            "timeSpentSeconds": self.seconds,
            "started": self.started.format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string(),
        });
        if let Some(note) = &self.note {
            entry["comment"] = note.clone();
        }
        entry
    }

    /// Reads an entry as Jira gives it.
    pub fn of(entry: &Value) -> Option<TimeEntry> {
        let started = entry["started"].as_str()?;
        Some(TimeEntry {
            seconds: entry["timeSpentSeconds"].as_i64()?,
            started: DateTime::<FixedOffset>::parse_from_str(started, "%Y-%m-%dT%H:%M:%S%.f%z")
                .ok()?,
            note: Some(note(entry)).filter(|note| !note.is_null()).cloned(),
            left: Left::Auto,
        })
    }

    /// Jira counts whole minutes.
    pub(super) fn round(&mut self) {
        self.seconds -= self.seconds % 60;
    }
}

impl Left {
    /// The part of an address that says what happens to the time that is left.
    pub(super) fn query(&self) -> String {
        match self {
            Left::Auto => "adjustEstimate=auto".into(),
            Left::Keep => "adjustEstimate=leave".into(),
            // Never hours, because in some languages Jira reads "1.5h" as 15 hours.
            Left::Set(seconds) => {
                let minutes = fields::minutes(&json!(seconds));
                format!("adjustEstimate=new&newEstimate={minutes}")
            }
        }
    }
}

/// The note of an entry. Null when there is nothing in it.
fn note(entry: &Value) -> &Value {
    let note = &entry["comment"];
    match note["content"].as_array() {
        Some(content) if !content.is_empty() => note,
        _ => &Value::Null,
    }
}

/// Whether two entries say the same. Null is one that is deleted.
pub(super) fn same(a: &Value, b: &Value) -> bool {
    if a.is_null() || b.is_null() {
        return a.is_null() && b.is_null();
    }
    let started = |entry: &Value| entry["started"].as_str().and_then(facts::time);
    let notes = (note(a), note(b));
    a["timeSpentSeconds"] == b["timeSpentSeconds"]
        && started(a) == started(b)
        && match notes.0.is_null() || notes.1.is_null() {
            true => notes.0 == notes.1,
            false => adf::same(notes.0, notes.1),
        }
}

/// The body that gives an entry these values. `theirs` is what Jira has, if it has it.
pub(super) fn body(to: &TimeEntry, theirs: &Value) -> Value {
    let mut body = to.json();
    if to.note.is_none() && !note(theirs).is_null() {
        // Without one, Jira keeps the note.
        body["comment"] = json!({"type": "doc", "version": 1, "content": []});
    }
    body
}

/// An entry in one line, such as "1h 30m: Called them".
pub fn entry_words(entry: &Value) -> String {
    let time = duration::in_hours(seconds(entry));
    match adf::plain(note(entry)) {
        note if note.is_empty() => time,
        note => format!("{time}: {note}"),
    }
}

fn seconds(entry: &Value) -> i64 {
    entry["timeSpentSeconds"].as_i64().unwrap_or(0)
}

/// Whether a later change of an entry can take the place of an earlier one. Not when what the
/// earlier one does to the time that is left would get lost.
pub(super) fn goes_into(later: &Change, earlier: &Change) -> bool {
    let left = |change: &Change| match change {
        Change::EditTime {
            to: TimeEntry { left, .. },
            ..
        }
        | Change::RemoveTime { left, .. } => Some(*left),
        _ => None,
    };
    match (left(later), left(earlier)) {
        (Some(Left::Set(_)), _) => true,
        (later, earlier) => later == earlier,
    }
}

/// Shows logged time in the entries and in the totals.
pub(super) fn apply(item: &mut WorkItem, edit: &Edit, me: &Person, time: &WorkTime) {
    let made = jira_time(edit.made);
    let mut entries = match item.fields["worklog"]["worklogs"].take() {
        Value::Array(entries) => entries,
        _ => Vec::new(),
    };
    let (more, left) = match &edit.change {
        Change::LogTime(entry) => {
            let ours = entry.json();
            // It arrived, and we don't know that yet.
            let is_here = entries.iter().any(|entry| {
                edit.first_try.is_some()
                    && entry["author"]["accountId"] == *me.id
                    && facts::time(entry["created"].as_str().unwrap_or_default())
                        .is_some_and(|created| created >= edit.made)
                    && same(entry, &ours)
            });
            match is_here {
                true => (0, Left::Keep),
                false => {
                    let mut new = ours;
                    new["id"] = json!(format!("{OWN}{}", edit.id));
                    for author in ["author", "updateAuthor"] {
                        new[author] = me.json();
                    }
                    for at in ["created", "updated"] {
                        new[at] = json!(made);
                    }
                    new["timeSpent"] = json!(duration::write(entry.seconds, time));
                    entries.push(new);
                    (entry.seconds, entry.left)
                }
            }
        }
        Change::EditTime { id, to, .. } => {
            match entries.iter_mut().find(|entry| entry["id"] == **id) {
                Some(entry) => {
                    let more = to.seconds - seconds(entry);
                    if let Some(fields) = entry.as_object_mut() {
                        fields.remove("comment");
                        fields.extend(to.json().as_object().cloned().unwrap_or_default());
                    }
                    entry["timeSpent"] = json!(duration::write(to.seconds, time));
                    entry["updated"] = json!(made);
                    (more, to.left)
                }
                None => (0, Left::Keep),
            }
        }
        Change::RemoveTime { id, left, .. } => {
            match entries.iter().position(|entry| entry["id"] == **id) {
                Some(at) => (-seconds(&entries.remove(at)), *left),
                None => (0, Left::Keep),
            }
        }
        _ => (0, Left::Keep),
    };
    item.fields["worklog"]["total"] = json!(entries.len());
    item.fields["worklog"]["worklogs"] = json!(entries);
    count(&mut item.fields, more, left, time);
}

/// Adds this to the time that was spent, and takes it off the time that is left.
fn count(all: &mut Value, more: i64, left: Left, time: &WorkTime) {
    let old = all[fields::REMAINING].as_i64();
    let new = match left {
        Left::Auto if more != 0 => Some((old.unwrap_or(0) - more).max(0)),
        Left::Set(seconds) => Some(seconds),
        _ => old,
    };
    if more != 0 {
        let spent = add_to(all, "timespent", more);
        fields::put_time(all, "timeSpent", spent, time);
        add_to(all, "aggregatetimespent", more);
    }
    if let Some(new) = new.filter(|_| new != old) {
        all[fields::REMAINING] = json!(new);
        fields::put_time(all, "remainingEstimate", new, time);
        add_to(all, "aggregatetimeestimate", new - old.unwrap_or(0));
    }
    if more == 0 && new == old {
        return;
    }
    for (progress, spent, left) in [
        ("progress", "timespent", fields::REMAINING),
        (
            "aggregateprogress",
            "aggregatetimespent",
            "aggregatetimeestimate",
        ),
    ] {
        let spent = all[spent].as_i64().unwrap_or(0);
        let total = spent + all[left].as_i64().unwrap_or(0);
        all[progress] = json!({"progress": spent, "total": total});
        if total > 0 {
            all[progress]["percent"] = json!(spent * 100 / total);
        }
    }
}

fn add_to(all: &mut Value, field: &str, more: i64) -> i64 {
    let new = (all[field].as_i64().unwrap_or(0) + more).max(0);
    all[field] = json!(new);
    new
}
