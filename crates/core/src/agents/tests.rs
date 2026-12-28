use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use super::*;

fn now() -> DateTime<Utc> {
    "2026-12-28T12:00:00Z".parse().unwrap()
}

/// As Jira gives it. It changed this many hours ago, and is called after that.
pub(crate) fn session(state: &str, category: &str, hours: i64) -> Value {
    let changed = now() - TimeDelta::hours(hours);
    json!({
        "sessionId": format!("s{hours}"), "state": state, "stateCategory": category,
        "authorAccountId": "kim", "agentAccountId": "robin", "isRovo": false,
        "invocationType": "ISSUE_ASSIGNMENT",
        "startTime": (changed - TimeDelta::minutes(5)).to_rfc3339(),
        "lastStateChangeAt": changed.to_rfc3339(), "convoAiAgentId": "c", "agentAri": "a",
    })
}

fn state_of(state: &str, category: &str) -> State {
    read(&json!([session(state, category, 1)])).unwrap()[0].state
}

#[test]
fn reads_every_state() {
    for (state, category, is) in [
        ("LOADING", "WORKING", State::Working),
        ("WORKING", "WORKING", State::Working),
        ("INPUT_REQUIRED", "NEEDS_INPUT", State::NeedsInput),
        ("AUTH_REQUIRED", "NEEDS_INPUT", State::NeedsInput),
        ("ARTEFACT_READY", "NEEDS_INPUT", State::NeedsInput),
        ("COMPLETED", "FINISHED", State::Finished),
        ("CANCELLED", "FINISHED", State::Finished),
        ("FAILED", "FINISHED", State::Failed),
        ("REJECTED", "FINISHED", State::Failed),
    ] {
        assert_eq!(state_of(state, category), is, "{state}");
    }
}

#[test]
fn unknown_state_goes_by_category() {
    assert_eq!(state_of("DREAMING", "NEEDS_INPUT"), State::NeedsInput);
    assert_eq!(state_of("DREAMING", "WORKING"), State::Working);
    assert_eq!(state_of("DREAMING", "DREAMING"), State::Finished);
}

#[test]
fn reads_who_and_how() {
    let mut raw = session("WORKING", "WORKING", 1);
    let one = |raw: &Value| read(&json!([raw])).unwrap().remove(0);
    let found = one(&raw);
    assert_eq!((&*found.id, &*found.agent), ("s1", "robin"));
    assert_eq!(found.by.as_deref(), Some("kim"));
    assert_eq!(found.changed, now() - TimeDelta::hours(1));
    assert_eq!(found.started, found.changed - TimeDelta::minutes(5));
    for (kind, start) in [
        ("ISSUE_ASSIGNMENT", Start::Assigned),
        ("ISSUE_WORKFLOW_ASSIGNMENT", Start::Moved),
        ("ISSUE_COMMENT_MENTION", Start::Mentioned),
        ("AUTOMATION", Start::Other),
    ] {
        raw["invocationType"] = kind.into();
        assert_eq!(one(&raw).start, start, "{kind}");
    }
    raw["authorAccountId"] = Value::Null;
    raw["invocationType"] = Value::Null;
    assert_eq!((one(&raw).by, one(&raw).start), (None, Start::Other));
}

#[test]
fn one_bad_entry_leaves_the_rest() {
    let mut bad = session("WORKING", "WORKING", 1);
    bad["agentAccountId"] = Value::Null;
    let mut undated = session("WORKING", "WORKING", 1);
    undated["startTime"] = "soon".into();
    let all = read(&json!([bad, undated, 3, session("WORKING", "WORKING", 2)])).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(&*all[0].id, "s2");
}

#[test]
fn newest_change_first() {
    let all = json!([
        session("COMPLETED", "FINISHED", 5),
        session("WORKING", "WORKING", 1),
        session("COMPLETED", "FINISHED", 9),
    ]);
    let ids: Vec<_> = read(&all)
        .unwrap()
        .iter()
        .map(|it| it.id.to_string())
        .collect();
    assert_eq!(ids, ["s1", "s5", "s9"]);
}

#[test]
fn what_is_no_list_isnt_read() {
    assert!(read(&Value::Null).is_none());
    assert!(read(&json!("text")).is_none());
    assert_eq!(read(&json!([])), Some(Vec::new()));
}

#[test]
fn the_card_shows_what_is_open() {
    let shown = |all: Value, is_done| {
        let all = read(&all).unwrap();
        current(&all, is_done, now()).map(|it| it.id.to_string())
    };
    let (working, waits) = (("WORKING", "WORKING"), ("INPUT_REQUIRED", "NEEDS_INPUT"));
    let (finished, failed) = (("COMPLETED", "FINISHED"), ("FAILED", "FINISHED"));
    let of = |(state, category): (&str, &str), hours| session(state, category, hours);

    assert_eq!(
        shown(json!([of(finished, 1), of(working, 2)]), false).unwrap(),
        "s2"
    );
    assert_eq!(
        shown(json!([of(waits, 1), of(working, 2)]), false).unwrap(),
        "s2"
    );
    assert_eq!(
        shown(json!([of(finished, 1), of(waits, 900)]), false).unwrap(),
        "s900"
    );
    assert_eq!(shown(json!([of(finished, 1)]), false), None);
    // Somebody has to look at it, but not forever.
    assert_eq!(shown(json!([of(failed, 23)]), false).unwrap(), "s23");
    assert_eq!(shown(json!([of(failed, 25)]), false), None);
    assert_eq!(shown(json!([of(finished, 1), of(failed, 2)]), false), None);
    // Nobody has to do anything for work that is done.
    assert_eq!(shown(json!([of(waits, 1)]), true), None);
    assert_eq!(shown(json!([of(failed, 1)]), true), None);
    assert_eq!(shown(json!([of(working, 1)]), true).unwrap(), "s1");
}

#[test]
fn words() {
    let all = [
        State::Working,
        State::NeedsInput,
        State::Finished,
        State::Failed,
    ];
    let words = all.map(State::words);
    assert_eq!(words, ["Working", "Needs input", "Finished", "Failed"]);
}
