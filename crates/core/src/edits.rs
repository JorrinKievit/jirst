//! Changes that Jira doesn't have yet, and how a work item looks with them.

mod send;
mod stored;
#[cfg(test)]
mod tests;

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{adf, model::WorkItem, store::StoreError};

pub(crate) use stored::with_edits;

/// What the id of a comment starts with while Jira doesn't have it.
const OWN_COMMENT: &str = "edit-";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Tells two people with the same name apart. Jira gives it only when we may see it.
    pub email: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusRef {
    pub id: String,
    pub name: String,
    /// As Jira gives it, for the category.
    pub json: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Before(u64),
    After(u64),
}

/// A move that the workflow allows from the status a work item has in Jira.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub id: String,
    pub name: String,
    pub to: StatusRef,
    pub has_form: bool,
    /// It keeps the status.
    pub looped: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Change {
    Status {
        from: StatusRef,
        to: StatusRef,
        transition: String,
        /// The fields as Jira takes them.
        form: Option<Value>,
    },
    /// A transition that keeps the status.
    Action {
        transition: String,
        name: String,
        form: Option<Value>,
    },
    Assignee {
        from: Option<Person>,
        to: Option<Person>,
    },
    Rank {
        field: String,
        place: Place,
        /// Our rank until Jira gives the real one, from [`crate::rank::between`].
        shown: String,
    },
    AddComment {
        body: Value,
        /// The move it was written with, until that is through.
        after: Option<i64>,
    },
    /// The id can be one of a comment that isn't sent yet.
    EditComment {
        id: String,
        from: Value,
        to: Value,
    },
    DeleteComment {
        id: String,
        from: Value,
    },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum EditState {
    Waiting,
    Sending,
    /// Jira has it, and the new version isn't here yet.
    Sent,
    /// Nobody can see whether it arrived, so the person has to say.
    Unsure,
    /// Someone else changed it. The value is as Jira gives it.
    Conflict {
        theirs: Value,
    },
    /// The move asks for more information now.
    NeedsForm,
    Refused {
        reason: String,
    },
}

/// A change made in Jirst that Jira has not confirmed yet.
#[derive(Clone, PartialEq)]
pub struct Edit {
    pub id: i64,
    pub item: u64,
    pub key: String,
    pub summary: String,
    pub change: Change,
    pub state: EditState,
    pub made: DateTime<Utc>,
    /// The connection was lost while it was sent, so Jira may have it.
    pub may_have_arrived: bool,
    /// Jira gave an error on it, and it goes out again at this time.
    pub next_try: Option<DateTime<Utc>>,
    pub(crate) tries: u32,
    pub(crate) first_try: Option<DateTime<Utc>>,
    pub(crate) last_try: Option<DateTime<Utc>>,
    /// Goes with a new comment to Jira, to find it back.
    pub(crate) marker: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("This is being sent. Try again in a moment.")]
    BeingSent,
    #[error("This work item is gone, or you can't see it any more")]
    Gone,
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for EditError {
    fn from(error: rusqlite::Error) -> EditError {
        EditError::Store(error.into())
    }
}

/// Without names and texts, so Jira content can't end up in a log.
macro_rules! debug_as {
    ($type:ty, $this:ident => $($format:tt)+) => {
        impl fmt::Debug for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let $this = self;
                write!(f, $($format)+)
            }
        }
    };
}
debug_as!(Person, it => "Person({})", it.id);
debug_as!(StatusRef, it => "StatusRef({})", it.id);
debug_as!(Transition, it => "Transition({} to {})", it.id, it.to.id);
debug_as!(Change, it => "{}", it.kind());
debug_as!(EditState, it => "{}", it.name());
debug_as!(Edit, it => "Edit({} {} {:?} {:?})", it.id, it.key, it.change, it.state);

impl Person {
    /// Reads a user as Jira gives it.
    pub fn of(user: &Value) -> Option<Person> {
        Some(Person {
            id: user["accountId"].as_str()?.into(),
            name: user["displayName"].as_str().unwrap_or_default().into(),
            email: user["emailAddress"].as_str().map(String::from),
        })
    }

    fn json(&self) -> Value {
        json!({"accountId": self.id, "displayName": self.name})
    }
}

impl StatusRef {
    /// Reads a status as Jira gives it.
    pub fn of(status: &Value) -> Option<StatusRef> {
        Some(StatusRef {
            id: status["id"].as_str()?.into(),
            name: status["name"].as_str()?.into(),
            json: status.clone(),
        })
    }
}

impl Transition {
    /// Reads a transition as Jira gives it.
    pub fn of(transition: &Value) -> Option<Transition> {
        // The documentation has `looped`, and the site sends `isLooped`.
        let looped = [&transition["isLooped"], &transition["looped"]];
        Some(Transition {
            id: transition["id"].as_str()?.into(),
            name: transition["name"].as_str()?.into(),
            to: StatusRef::of(&transition["to"])?,
            has_form: transition["hasScreen"].as_bool().unwrap_or(false),
            looped: looped.iter().any(|it| it.as_bool() == Some(true)),
        })
    }
}

/// What a change is about. Changes of the same thing go to Jira in the order they were made.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Subject {
    /// Of a work item.
    Workflow(u64),
    Assignee(u64),
    /// Of the whole site, because a place depends on the others.
    Ranks,
    Comment(String),
    NewComment(i64),
}

impl Change {
    fn kind(&self) -> &'static str {
        match self {
            Change::Status { .. } => "Status",
            Change::Action { .. } => "Action",
            Change::Assignee { .. } => "Assignee",
            Change::Rank { .. } => "Rank",
            Change::AddComment { .. } => "AddComment",
            Change::EditComment { .. } => "EditComment",
            Change::DeleteComment { .. } => "DeleteComment",
        }
    }

    /// The value before and after, as Jira gives them. `None` for a change that isn't a value:
    /// a place, an action or a new comment.
    fn values(&self) -> Option<(Value, Value)> {
        let person = |person: &Option<Person>| person.as_ref().map_or(Value::Null, Person::json);
        match self {
            Change::Status { from, to, .. } => Some((from.json.clone(), to.json.clone())),
            Change::Assignee { from, to } => Some((person(from), person(to))),
            Change::EditComment { from, to, .. } => Some((from.clone(), to.clone())),
            Change::DeleteComment { from, .. } => Some((from.clone(), Value::Null)),
            Change::Action { .. } | Change::Rank { .. } | Change::AddComment { .. } => None,
        }
    }

    /// Makes it start from another value, as [`Change::values`] gives it.
    fn set_from(&mut self, value: &Value) {
        match self {
            Change::Status { from, .. } => {
                if let Some(status) = StatusRef::of(value) {
                    *from = status;
                }
            }
            Change::Assignee { from, .. } => *from = Person::of(value),
            Change::EditComment { from, .. } | Change::DeleteComment { from, .. } => {
                *from = value.clone();
            }
            Change::Action { .. } | Change::Rank { .. } | Change::AddComment { .. } => {}
        }
    }

    /// Whether two of its values are equal, whatever else Jira says about them.
    fn is_same(&self, a: &Value, b: &Value) -> bool {
        match self {
            Change::Status { .. } => a["id"] == b["id"],
            Change::Assignee { .. } => a["accountId"] == b["accountId"],
            _ => adf::same(a, b),
        }
    }

    /// Whether this takes the place of a refused change of the same thing. An action has nothing to
    /// do with a move to another status, nor with another action.
    pub fn replaces(&self, refused: &Change) -> bool {
        match (self, refused) {
            (
                Change::Action { transition, .. },
                Change::Action {
                    transition: old, ..
                },
            ) => transition == old,
            (Change::Action { .. }, _) | (_, Change::Action { .. }) => false,
            _ => true,
        }
    }

    /// Whether someone filled in a form for it.
    pub fn is_filled_in(&self) -> bool {
        match self {
            Change::Status { form, .. } | Change::Action { form, .. } => {
                let fields = form.as_ref().and_then(Value::as_object);
                fields.is_some_and(|fields| !fields.is_empty())
            }
            _ => false,
        }
    }

    fn has_form(&self) -> bool {
        match self {
            Change::Status { form, .. } | Change::Action { form, .. } => form.is_some(),
            _ => false,
        }
    }

    /// The edit that made this comment, when Jira doesn't have it yet.
    fn own_comment(&self) -> Option<i64> {
        match self {
            Change::EditComment { id, .. } | Change::DeleteComment { id, .. } => {
                id.strip_prefix(OWN_COMMENT)?.parse().ok()
            }
            _ => None,
        }
    }
}

impl EditState {
    fn name(&self) -> &'static str {
        match self {
            EditState::Waiting => "Waiting",
            EditState::Sending => "Sending",
            EditState::Sent => "Sent",
            EditState::Unsure => "Unsure",
            EditState::Conflict { .. } => "Conflict",
            EditState::NeedsForm => "NeedsForm",
            EditState::Refused { .. } => "Refused",
        }
    }
}

impl Edit {
    fn subject(&self) -> Subject {
        match &self.change {
            Change::Status { .. } | Change::Action { .. } => Subject::Workflow(self.item),
            Change::Assignee { .. } => Subject::Assignee(self.item),
            Change::Rank { .. } => Subject::Ranks,
            Change::AddComment { .. } => Subject::NewComment(self.id),
            Change::EditComment { id, .. } | Change::DeleteComment { id, .. } => {
                Subject::Comment(id.clone())
            }
        }
    }

    /// Whether Jira certainly doesn't have it.
    fn is_untouched(&self) -> bool {
        !matches!(self.state, EditState::Sending | EditState::Sent) && !self.may_have_arrived
    }

    fn is_refused(&self) -> bool {
        matches!(self.state, EditState::Refused { .. })
    }
}

/// Makes a work item look the way it will be when Jira has these edits of it.
fn apply(item: &mut WorkItem, edits: &[Edit], me: &Person) {
    for edit in edits.iter().filter(|edit| !edit.is_refused()) {
        let time = jira_time(edit.made);
        if edit.made > item.updated {
            item.updated = edit.made;
            item.fields["updated"] = json!(time);
        }
        match &edit.change {
            Change::Status { to, .. } => item.fields["status"] = to.json.clone(),
            Change::Action { .. } => {}
            Change::Assignee { to: Some(to), .. } => item.fields["assignee"] = to.json(),
            Change::Assignee { to: None, .. } => {
                if let Some(fields) = item.fields.as_object_mut() {
                    fields.remove("assignee");
                }
            }
            Change::Rank { field, shown, .. } => item.fields[field.as_str()] = json!(shown),
            Change::AddComment { body, .. } => change_comments(item, |comments| {
                // It arrived, and we don't know that yet.
                let is_here = comments.iter().any(|comment| {
                    edit.first_try.is_some()
                        && comment["author"]["accountId"] == *me.id
                        && crate::facts::time(comment["created"].as_str().unwrap_or_default())
                            .is_some_and(|created| created >= edit.made)
                        && adf::same(&comment["body"], body)
                });
                if !is_here {
                    comments.push(json!({
                        "id": format!("{OWN_COMMENT}{}", edit.id), "body": body,
                        "author": me.json(), "updateAuthor": me.json(),
                        "created": time, "updated": time,
                    }));
                }
            }),
            Change::EditComment { id, to, .. } => change_comments(item, |comments| {
                for comment in comments.iter_mut().filter(|comment| comment["id"] == **id) {
                    comment["body"] = to.clone();
                    comment["updated"] = json!(time);
                }
            }),
            Change::DeleteComment { id, .. } => {
                change_comments(item, |comments| {
                    comments.retain(|comment| comment["id"] != **id);
                });
            }
        }
    }
}

fn change_comments(item: &mut WorkItem, change: impl FnOnce(&mut Vec<Value>)) {
    let comments = item.fields["comment"]["comments"].take();
    let mut comments = match comments {
        Value::Array(comments) => comments,
        _ => Vec::new(),
    };
    change(&mut comments);
    item.fields["comment"]["total"] = json!(comments.len());
    item.fields["comment"]["comments"] = json!(comments);
}

fn jira_time(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string()
}
