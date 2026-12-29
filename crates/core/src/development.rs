//! The branches, commits and pull requests of a work item, as far as it holds them itself. The
//! shape of that field isn't documented, so everything here can be missing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    adf,
    api::{ApiError, Client},
    search::fold,
};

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

/// One pull request, on GitHub, GitLab or another site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub name: String,
    pub url: String,
    pub state: Option<PullRequestState>,
    /// Still open, and not ready for others.
    pub is_draft: bool,
}

impl PullRequest {
    /// `None` without an address that is safe to open.
    fn of(it: &Value) -> Option<PullRequest> {
        let url = it["entityUrl"].as_str()?;
        if !adf::is_safe_link(url) || url.starts_with("mailto:") {
            return None;
        }
        let name = it["name"].as_str().filter(|it| !it.trim().is_empty());
        let status = it["status"].as_str();
        Some(PullRequest {
            name: name.unwrap_or(url).into(),
            url: url.into(),
            state: match status {
                Some("OPEN" | "DRAFT" | "QUEUED") => Some(PullRequestState::Open),
                Some("MERGED") => Some(PullRequestState::Merged),
                Some("DECLINED") => Some(PullRequestState::Declined),
                _ => None,
            },
            is_draft: status == Some("DRAFT"),
        })
    }
}

const PULL_REQUESTS: &str = "query PullRequests($id: ID!) { jira { issueById(id: $id) { \
    linkedPullRequests { details { name entityUrl status lastUpdated } } } } }";

impl Client {
    /// The pull requests of a work item, the one that changed last first. Jira gives at most 50.
    pub(crate) fn pull_requests(&self, item: u64) -> Result<Vec<PullRequest>, ApiError> {
        let id = format!("ari:cloud:jira:{}:issue/{item}", self.cloud()?);
        let mut answer = self.graphql("PullRequests", PULL_REQUESTS, &json!({"id": id}))?;
        let found = answer["jira"]["issueById"]["linkedPullRequests"]["details"].take();
        let Value::Array(mut all) = found else {
            return Err(ApiError::Unexpected("no pull requests".into()));
        };
        all.sort_by(|a, b| b["lastUpdated"].as_str().cmp(&a["lastUpdated"].as_str()));
        Ok(all.iter().filter_map(PullRequest::of).collect())
    }
}

impl Development {
    /// The furthest that it is, such as "2 pull requests, merged".
    pub fn words(&self) -> String {
        let count = |count: u32, name: &str, plural: &str| match count {
            1 => format!("1 {name}"),
            count => format!("{count} {plural}"),
        };
        let state = self.state.map(|state| match state {
            PullRequestState::Open => ", open",
            PullRequestState::Merged => ", merged",
            PullRequestState::Declined => ", declined",
        });
        match self {
            it if it.pull_requests > 0 => {
                let text = count(it.pull_requests, "pull request", "pull requests");
                text + state.unwrap_or_default()
            }
            it if it.commits > 0 => count(it.commits, "commit", "commits"),
            it if it.branches > 0 => count(it.branches, "branch", "branches"),
            _ => String::new(),
        }
    }
}

/// The most characters in a branch name of ours.
const LONGEST: usize = 60;

/// A name for a branch, from the key and the start of the summary. Only plain letters, digits and
/// `-`, so every shell and every file system takes it as it is.
pub fn branch_name(key: &str, summary: &str) -> String {
    let mut name = key.to_string();
    let words = fold(summary).replace(['\'', '’'], "");
    let words = words.split(|c: char| !c.is_ascii_alphanumeric());
    for word in words.filter(|word| !word.is_empty()) {
        let room = LONGEST.saturating_sub(name.len() + 1);
        let is_first = name.len() == key.len();
        if room == 0 || (word.len() > room && !is_first) {
            break;
        }
        name.push('-');
        name.push_str(&word[..word.len().min(room)]);
    }
    name
}

/// Whether the field says something, also when [`read`] can't tell what.
pub fn has_some(field: &Value) -> bool {
    !field.is_null() && field != "" && field != "{}"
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
    fn names_a_branch() {
        for (summary, name) in [
            ("Quote preview", "ABC-114-quote-preview"),
            (
                "  Don't: 50% (één) Prüfung?! ",
                "ABC-114-dont-50-een-prufung",
            ),
            ("見積プレビュー", "ABC-114"),
            ("見積 PDF プレビュー", "ABC-114-pdf"),
            ("", "ABC-114"),
            ("$(rm -rf ~); `x` && \"y\"", "ABC-114-rm-rf-x-y"),
        ] {
            assert_eq!(branch_name("ABC-114", summary), name);
        }
        // Words stay whole, unless there is only one.
        let name = branch_name("ABC-114", &"word ".repeat(30));
        assert_eq!(name, format!("ABC-114{}", "-word".repeat(10)));
        let name = branch_name("ABC-114", &"x".repeat(100));
        assert_eq!(name.len(), 60);
        // It can fit to the last character.
        let name = branch_name("ABC-114", &format!("{} more", "x".repeat(52)));
        assert_eq!(name, format!("ABC-114-{}", "x".repeat(52)));
    }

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
