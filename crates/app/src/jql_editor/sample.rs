//! A made-up site for the gallery and the tests.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use gpui_kit::App;
use jirst_core::{
    api::ApiError,
    ask::{Among, FormField, Questions},
    edits::{Person, Transition},
    facts::Index,
    jql::{Names, PieceKind, Query, pieces, write},
    query::{Asked, Columns, JqlWords, PersonIn, Suggestion, SuggestionKind, suggest},
};
use serde_json::json;

use super::Knows;
use crate::sample::PEOPLE;

/// The account id of the first person in the sample board.
pub const SOMEONE: &str = "712020:0a1b2c3d-4e5f";
/// The one field that Jira doesn't know here.
const UNKNOWN: &str = "harbor";

/// Answers as Jira does, without waiting.
#[derive(Default)]
pub struct Jira {
    /// Every question it got.
    pub asked: Mutex<Vec<String>>,
}

impl Jira {
    fn note(&self, question: String) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.push(question);
    }
}

pub struct Sample {
    pub jira: Arc<Jira>,
    words: JqlWords,
    names: Names,
    index: Index,
}

fn value(text: &str, insert: &str) -> Suggestion {
    Suggestion {
        text: text.into(),
        insert: insert.into(),
        kind: SuggestionKind::Value,
    }
}

impl Default for Sample {
    fn default() -> Sample {
        const USER: &str = "com.atlassian.jira.user.ApplicationUser";
        let field = |name: &str, kind: &str, operators: &[&str]| {
            json!({"insert": name, "name": name.trim_matches('"'), "custom": null, "types": [kind],
                "operators": operators, "auto": kind != "Date", "sorts": true, "searches": true})
        };
        let equal = ["=", "!=", "in", "not in", "is", "is not"];
        let words = json!({
            "fields": [
                field("assignee", USER, &equal),
                field("created", "Date", &["<", "<=", ">", ">="]),
                field("labels", "Label", &equal),
                field("priority", "Priority", &equal),
                field("project", "Project", &equal),
                field("reporter", USER, &equal),
                field("status", "Status", &["=", "in", "was", "changed"]),
                field("\"Story Points\"", "Number", &["=", "<", ">"]),
            ],
            "functions": [
                {"insert": "currentUser()", "list": false, "types": [USER]},
                {"insert": "membersOf(\"\")", "list": true, "types": [USER]},
                {"insert": "startOfWeek()", "list": false, "types": ["Date"]},
            ],
        });
        Sample {
            jira: Arc::default(),
            words: serde_json::from_value(words).expect("the sample has all words"),
            names: Names::default(),
            index: Index::default(),
        }
    }
}

impl Knows for Sample {
    fn suggest(&self, jql: &str, caret: usize, _: &App) -> Option<Asked> {
        let mut asked = suggest(jql, caret, &self.words, &self.names, &self.index);
        // The local copy of this site has only statuses.
        if let Some((field, typed, _)) = &asked.ask
            && field == "status"
        {
            let all = [("Doing", "Doing"), ("Done", "Done"), ("To do", "\"To do\"")];
            let typed = typed.to_lowercase();
            let all = all.map(|(text, insert)| value(text, insert)).into_iter();
            let fits = all.filter(|it| it.text.to_lowercase().starts_with(&typed));
            asked.now.splice(0..0, fits);
        }
        Some(asked)
    }

    fn people(&self, jql: &str, _: &App) -> Vec<PersonIn> {
        let person = |piece: jirst_core::jql::Piece| {
            let is_value = matches!(piece.kind, PieceKind::Value | PieceKind::Text);
            let id = jql[piece.range.clone()].trim_matches('"').to_string();
            (is_value && id.starts_with("712020:")).then(|| PersonIn {
                range: piece.range,
                name: (id == SOMEONE).then(|| PEOPLE[0].to_string()),
                id,
            })
        };
        pieces(jql).into_iter().filter_map(person).collect()
    }

    fn can_answer(&self, query: &Query, _: &App) -> bool {
        !write(query).contains(UNKNOWN)
    }

    fn questions(&self, _: &App) -> Option<Arc<dyn Questions>> {
        Some(self.jira.clone())
    }
}

impl Questions for Jira {
    fn check(&self, jql: &str) -> Result<Vec<String>, ApiError> {
        self.note(format!("check {jql}"));
        let reason = format!("Field '{UNKNOWN}' does not exist or you do not have permission.");
        let reason = jql.contains(UNKNOWN).then_some(reason);
        Ok(reason.into_iter().collect())
    }

    fn suggestions(
        &self,
        field: &str,
        typed: &str,
        _: Option<&str>,
    ) -> Result<Vec<Suggestion>, ApiError> {
        self.note(format!("{field} {typed}"));
        let all = match field {
            "assignee" | "reporter" => vec![
                value(PEOPLE[0], SOMEONE),
                value(
                    "Dolores from the harbour desk - dolores@example.com",
                    "712020:ffff-0001",
                ),
            ],
            "status" => vec![
                value("Done", "Done"),
                value("Docked", "Docked"),
                value("Docked late", "\"Docked late\""),
            ],
            _ => Vec::new(),
        };
        let typed = typed.to_lowercase();
        let fits = |it: &Suggestion| it.text.to_lowercase().starts_with(&typed);
        Ok(all.into_iter().filter(fits).collect())
    }

    // The editor asks none of these.
    fn transitions(&self, _: u64) -> Result<Vec<Transition>, ApiError> {
        Err(ApiError::Offline)
    }
    fn form(&self, _: u64, _: &str) -> Result<Vec<FormField>, ApiError> {
        Err(ApiError::Offline)
    }
    fn assignable(&self, _: Among<'_>, _: &str) -> Result<Vec<Person>, ApiError> {
        Err(ApiError::Offline)
    }
    fn mentionable(&self, _: Among<'_>, _: &str) -> Result<Vec<Person>, ApiError> {
        Err(ApiError::Offline)
    }
    fn query(&self, _: &str, _: u32) -> Result<Vec<u64>, ApiError> {
        Err(ApiError::Offline)
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Result<(Vec<u64>, Option<String>), ApiError> {
        Err(ApiError::Offline)
    }
    fn columns(&self, _: Option<&str>) -> Result<Columns, ApiError> {
        Err(ApiError::Offline)
    }
    fn find_key(&self, _: &str) -> Result<Option<u64>, ApiError> {
        Err(ApiError::Offline)
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Result<Vec<String>, ApiError> {
        Err(ApiError::Offline)
    }
    fn threads(&self, _: u64) -> Result<HashMap<String, Option<String>>, ApiError> {
        Err(ApiError::Offline)
    }
    fn file(&self, _: &str, _: bool) -> Result<Vec<u8>, ApiError> {
        Err(ApiError::Offline)
    }
}
