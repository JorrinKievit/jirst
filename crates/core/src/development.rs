//! The branches, commits and pull requests of a work item, as far as it holds them itself. The
//! shape of that field isn't documented, so everything here can be missing.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The type of the field, at the end of its full name.
pub(crate) const FIELD_TYPE: &str = "devsummarycf";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PullRequestState {
    Open,
    Merged,
    Declined,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Development {
    pub branches: u32,
    pub commits: u32,
    pub pull_requests: u32,
    /// Of the pull requests together, as Jira sums them up.
    pub state: Option<PullRequestState>,
    /// `None` without builds.
    pub builds_failed: Option<bool>,
}

/// `None` when there is nothing, or when Jirst can't read it.
pub fn read(field: &Value) -> Option<Development> {
    let text = field.as_str()?;
    if !text.starts_with('{') {
        return None;
    }
    // A short summary of some parts comes first, and all of them as JSON behind it.
    let (short, json) = match text.split_once("json=") {
        Some((short, json)) => (short, first_json(json)),
        None => (text, Value::Null),
    };
    let summary = match &json["cachedValue"]["summary"] {
        Value::Null => &json["summary"],
        summary => summary,
    };
    let part = |name: &str, key: &str| match &summary[name]["overall"][key] {
        Value::Null => short_part(short, name, key),
        value => Some(value.as_str().map_or(value.to_string(), String::from)),
    };
    let number = |name: &str, key: &str| part(name, key)?.parse::<u32>().ok();
    let count = |name: &str| {
        let count = number(name, "count").or_else(|| number(name, "stateCount"));
        count.unwrap_or_default()
    };
    let development = Development {
        branches: count("branch"),
        commits: count("repository"),
        pull_requests: count("pullrequest"),
        state: match part("pullrequest", "state").as_deref() {
            Some("OPEN") => Some(PullRequestState::Open),
            Some("MERGED") => Some(PullRequestState::Merged),
            Some("DECLINED") => Some(PullRequestState::Declined),
            _ => None,
        },
        builds_failed: match count("build") {
            0 => None,
            _ => number("build", "failedBuildCount").map(|failed| failed > 0),
        },
    };
    (development != Development::default()).then_some(development)
}

/// Without looking at what comes behind it.
fn first_json(text: &str) -> Value {
    let mut all = serde_json::Deserializer::from_str(text).into_iter();
    all.next().and_then(Result::ok).unwrap_or_default()
}

/// `MERGED` from `{pullrequest={dataType=pullrequest, state=MERGED}}`.
fn short_part(text: &str, name: &str, key: &str) -> Option<String> {
    let (_, part) = text.split_once(&format!("{name}={{"))?;
    let (part, _) = part.split_once('}')?;
    let mut pairs = part.split(',').filter_map(|pair| pair.split_once('='));
    let (_, value) = pairs.find(|(its, _)| its.trim() == key)?;
    Some(value.trim().into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_development() {
        let short = "{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}, json=";
        let summary = json!({
            "pullrequest": {"overall": {"count": 3, "stateCount": 2, "state": "MERGED"}},
            "branch": {"overall": {"count": 1}},
            "repository": {"overall": {"count": 5}},
            "build": {"overall": {"count": 2, "failedBuildCount": 1}},
        });
        let json = json!({"cachedValue": {"errors": [], "summary": summary}, "isStale": true});
        let all = Development {
            branches: 1,
            commits: 5,
            pull_requests: 3,
            state: Some(PullRequestState::Merged),
            builds_failed: Some(true),
        };
        assert_eq!(read(&json!(format!("{short}{json}}}"))), Some(all));

        let only_short = Some(Development {
            pull_requests: 2,
            state: Some(PullRequestState::Merged),
            ..Development::default()
        });
        for json in ["{...}}", "{\"cachedValue\": {\"summ", "", "{}}"] {
            let field = json!(format!("{short}{json}"));
            assert_eq!(read(&field), only_short, "{json}");
        }
        let commits = json!("{repository={count=4, dataType=repository}}");
        assert_eq!(read(&commits).unwrap().commits, 4);

        for odd in [
            json!("{}"),
            json!(""),
            json!("{pullrequest={state=MER"),
            json!("{pullrequest={stateCount=-1}}"),
            json!("{json={\"cachedValue\":{\"summary\":[1]}}}"),
            json!("branch={count=1}"),
            json!({"pullrequest": 1}),
            json!(null),
        ] {
            assert_eq!(read(&odd), None, "{odd}");
        }
    }
}
