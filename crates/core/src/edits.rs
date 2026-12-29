//! Changes that Jira doesn't have yet, and how a work item looks with them.

mod batch;
mod create;
mod epics;
pub(crate) mod fields;
mod files;
mod lifecycle;
mod links;
mod many;
mod people;
pub(crate) mod scenario;
mod send;
mod stored;
#[cfg(test)]
mod tests;
mod time;

use std::fmt;

use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{adf, duration::WorkTime, model::WorkItem, service, store::StoreError};

pub use create::{NOT_IN_JIRA, NewItem, is_new, new_id, new_key};
pub(crate) use create::{differences, with_real_ids};
pub use fields::open_sprint;
pub(crate) use fields::{moved_sprint, subtasks};
pub(crate) use files::{
    FILE_CHANGED, Outgoing, Real, UPLOAD_LIMIT, Upload, change_pictures, mark_of, marks_in,
    name_of, new_ids,
};
pub use files::{
    FileFrom, NewFile, bring_along, mark_in, name_in_jira, new_mark, picture_names, waiting_id,
    without_waiting,
};
pub use lifecycle::MoveTo;
pub(crate) use lifecycle::{is_deleted, is_hidden};
pub use many::{MOST_AT_ONCE, Move, shared_fields, shared_moves};
pub(crate) use stored::{add_steps, all_edits, board_with_edits, edits_of, with_edits};
pub use time::entry_words;

/// What the id of a comment, a link, a file or logged time starts with while Jira doesn't have it.
pub(crate) const OWN: &str = "edit-";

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

/// The other work item of a link.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkEnd {
    pub id: u64,
    /// As `issuelinks` has it, with its key, summary, status and work type.
    pub shown: Value,
}

/// One entry in the work log.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeEntry {
    /// Jira counts whole minutes, so the rest is dropped.
    pub seconds: i64,
    pub started: DateTime<FixedOffset>,
    pub note: Option<Value>,
    pub left: Left,
}

/// What logging time does to the time that is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Left {
    /// Less by what was logged, but never below nothing.
    Auto,
    Keep,
    /// In seconds.
    Set(i64),
}

/// A link to an address outside the site.
#[derive(Clone, PartialEq, Eq)]
pub struct WebLink {
    /// A temporary one while Jira doesn't have it.
    pub id: u64,
    pub url: String,
    pub title: String,
    /// There is a change that Jira doesn't have yet.
    pub waiting: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Change {
    Status {
        from: StatusRef,
        to: StatusRef,
        transition: String,
        /// What someone filled in, by field and with the values as in [`Change::Field`].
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
        /// The person chose that the customer reads it. Without that, it never goes to a request.
        #[serde(default)]
        to_customer: bool,
        /// The comment that this one answers. Jira puts it in the thread of that one.
        #[serde(default)]
        reply_to: Option<String>,
    },
    /// An internal note on a request, which customers can't read. Jira takes only plain text.
    AddNote {
        text: String,
    },
    /// The id can be one of a comment that isn't sent yet.
    EditComment {
        id: String,
        from: Value,
        to: Value,
        /// The person knows that the customer reads it. A note stays internal without that.
        #[serde(default)]
        to_customer: bool,
    },
    DeleteComment {
        id: String,
        from: Value,
    },
    /// The values are as Jira gives them, with their names, and null is empty. A sprint is one of
    /// a work item, or [`crate::ask::SprintChoice::json`]. Only the open one counts, so the
    /// closed ones stay. Time is `timeoriginalestimate` or `timeestimate`, in seconds.
    Field {
        field: String,
        name: String,
        from: Value,
        to: Value,
    },
    /// What someone added to a list and took out of it, so what others do to it stays.
    Items {
        field: String,
        name: String,
        add: Vec<Value>,
        remove: Vec<Value>,
    },
    /// The estimate of a board, which can also be changed when it isn't on the screen of the
    /// work item. `field` is the one in the settings of the board.
    Estimate {
        board: String,
        field: String,
        from: Option<f64>,
        to: Option<f64>,
    },
    /// Whether it is on a team-managed board that has a backlog and no sprints, or in that backlog.
    OnBoard {
        board: String,
        on: bool,
    },
    /// Of an epic in a company-managed space. The colours are those of before and after, from
    /// [`Store::epic_colour`](crate::store::Store::epic_colour). Without one of the two, that one
    /// stays as it is.
    Epic {
        colour: Option<(String, String)>,
        done: Option<bool>,
    },
    /// The work item itself, with a temporary id from [`new_id`].
    Create(NewItem),
    /// A link to another work item. `kind` is as Jira lists it. Outward means that this one
    /// "blocks" the other.
    Link {
        kind: Value,
        outward: bool,
        other: LinkEnd,
    },
    /// The id can be one of a link that isn't sent yet, seen from either side.
    Unlink {
        id: String,
        outward: bool,
        kind: Value,
        other: LinkEnd,
    },
    /// Without an id a new one, unless this work item has that address already. The id can be one
    /// of a web link that isn't sent yet.
    WebLink {
        id: Option<u64>,
        url: String,
        title: String,
    },
    RemoveWebLink {
        id: u64,
        url: String,
        title: String,
    },
    LogTime(TimeEntry),
    /// The entries are as Jira gives them. The id can be one that isn't sent yet. Then this
    /// takes its place, also in what happens to the time that is left.
    EditTime {
        id: String,
        from: Value,
        to: TimeEntry,
    },
    RemoveTime {
        id: String,
        from: Value,
        left: Left,
    },
    /// Whether someone watches it. That can be someone else.
    Watch {
        person: Person,
        on: bool,
    },
    Vote {
        on: bool,
    },
    /// An email from Jira about this work item, with a plain text.
    Share {
        to: Vec<Person>,
        note: String,
    },
    AddFile {
        name: String,
        /// In bytes. Not known yet for a file that is still at another work item.
        size: u64,
        from: FileFrom,
        /// For a picture in a text, from [`new_mark`].
        mark: Option<String>,
    },
    /// The id can be one of a file that isn't sent yet.
    RemoveFile {
        id: String,
        name: String,
    },
    /// To another space, work type or parent, with its sub-tasks.
    Move(MoveTo),
    /// Its sub-tasks go along with these three.
    Archive,
    Restore,
    /// The sub-tasks are those that the question named, with their keys. Jira gets this only
    /// while there are no others. They aren't in [`Change::names`], because it doesn't have to
    /// wait for a new one: that goes away with it.
    Delete {
        subtasks: Vec<(u64, String)>,
    },
}

/// One of several changes that are saved together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub item: u64,
    pub change: Change,
    /// The places of earlier steps that Jira has to have first. Waiting for a new work item that
    /// the change is about or names goes without saying. A new work item itself waits for no
    /// other one than its parent.
    pub after: Vec<usize>,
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
    /// The edits that Jira has to have first.
    pub after: Vec<i64>,
    /// The files or own notes that the work item had before the first try to add this one.
    pub(crate) there: Option<Vec<String>>,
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
    #[error("The customer would read this. Choose a reply to the customer or an internal note.")]
    ServiceSpace,
    #[error("Only a request from a customer can have internal notes")]
    NoRequest,
    #[error("A sub-task is always in the sprint of its parent")]
    SprintOfSubtask,
    #[error("These changes would wait for each other forever")]
    Circle,
    #[error("The address of a web link has to start with https:// or http://")]
    Address,
    #[error("This work item is being moved. Try again when that is done.")]
    Moving,
    #[error("Log at least a minute")]
    NoTime,
    /// The largest size in bytes.
    #[error("This file is larger than the {} that this site allows", files::in_words(*.0))]
    TooLarge(u64),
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
debug_as!(LinkEnd, it => "LinkEnd({})", it.id);
debug_as!(TimeEntry, it => "TimeEntry({} s)", it.seconds);
debug_as!(WebLink, it => "WebLink({})", it.id);
debug_as!(NewItem, it => "NewItem({})", it.space["id"]);
debug_as!(MoveTo, it => "MoveTo({})", it.space["id"]);
debug_as!(NewFile, it => "NewFile({} bytes)", it.size);
debug_as!(FileFrom, it => "{}", match it {
    FileFrom::Kept(_) => "Kept",
    FileFrom::Disk { .. } => "Disk",
    FileFrom::Jira { .. } => "Jira",
});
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

    /// As Jira gives it.
    pub fn json(&self) -> Value {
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
    /// The new notes of a work item. They look alike, so one at a time.
    Notes(u64),
    Field(u64, String),
    OnBoard(u64, String),
    EpicColour(u64),
    EpicDone(u64),
    New(u64),
    /// Its kind, and the work item that "blocks" the other. The same from both sides.
    Link(String, u64, u64),
    /// Of a work item, by its id or else its address.
    WebLink(u64, String),
    /// Every web link of a work item. Another edit can be about the same address or id.
    WebLinks(u64),
    /// All logged time of a work item, and the time that is left.
    Time(u64),
    Entry(String),
    NewEntry(i64),
    Watch(u64, String),
    Vote(u64),
    Share(i64),
    /// Files with the same name, because then nobody can see which one arrived. The size of one
    /// that is still at another work item isn't known.
    File(u64, String),
    OldFile(String),
    /// Of a work item: whether it is archived.
    Archived(u64),
    Moved(u64),
    Deleted(u64),
}

impl Change {
    /// The other work items in it, such as a parent that it gets.
    pub fn names(&self) -> Vec<u64> {
        let id = match self {
            Change::Link { other, .. } | Change::Unlink { other, .. } => Some(other.id),
            Change::Create(new) => new.parent(),
            Change::Move(to) => to.parent,
            Change::Field { field, to, .. } if field == "parent" => create::item_in(to),
            Change::Rank { place, .. } => match place {
                Place::Before(id) | Place::After(id) => Some(*id),
            },
            _ => None,
        };
        id.into_iter().collect()
    }

    /// The other end of a link that this makes or removes.
    pub fn other_end(&self) -> Option<&LinkEnd> {
        self.link().map(|(_, _, other)| other)
    }

    fn kind(&self) -> &'static str {
        match self {
            Change::Status { .. } => "Status",
            Change::Action { .. } => "Action",
            Change::Assignee { .. } => "Assignee",
            Change::Rank { .. } => "Rank",
            Change::AddComment { .. } => "AddComment",
            Change::AddNote { .. } => "AddNote",
            Change::EditComment { .. } => "EditComment",
            Change::DeleteComment { .. } => "DeleteComment",
            Change::Field { .. } => "Field",
            Change::Items { .. } => "Items",
            Change::Estimate { .. } => "Estimate",
            Change::OnBoard { .. } => "OnBoard",
            Change::Epic { .. } => "Epic",
            Change::Create(_) => "Create",
            Change::Link { .. } => "Link",
            Change::Unlink { .. } => "Unlink",
            Change::WebLink { .. } => "WebLink",
            Change::RemoveWebLink { .. } => "RemoveWebLink",
            Change::LogTime(_) => "LogTime",
            Change::EditTime { .. } => "EditTime",
            Change::RemoveTime { .. } => "RemoveTime",
            Change::Watch { .. } => "Watch",
            Change::Vote { .. } => "Vote",
            Change::Share { .. } => "Share",
            Change::AddFile { .. } => "AddFile",
            Change::RemoveFile { .. } => "RemoveFile",
            Change::Move(_) => "Move",
            Change::Archive => "Archive",
            Change::Restore => "Restore",
            Change::Delete { .. } => "Delete",
        }
    }

    /// What it changes, in one line such as "Priority: Low to High".
    pub fn words(&self) -> String {
        let person = |person: &Option<Person>| match person {
            Some(person) => person.name.clone(),
            None => "Unassigned".into(),
        };
        match self {
            Change::Status { from, to, .. } => format!("Status: {} to {}", from.name, to.name),
            Change::Action { name, .. } => name.clone(),
            Change::Assignee { from, to } => {
                format!("Assignee: {} to {}", person(from), person(to))
            }
            Change::Rank { .. } => "New place in the order".into(),
            Change::AddComment {
                body, to_customer, ..
            } => {
                let kind = if *to_customer {
                    "New reply to customer"
                } else {
                    "New comment"
                };
                format!("{kind}: {}", adf::plain(body))
            }
            Change::AddNote { text } => {
                let words: Vec<&str> = text.split_whitespace().collect();
                format!("New internal note: {}", words.join(" "))
            }
            Change::EditComment { to, .. } => format!("Changed comment: {}", adf::plain(to)),
            Change::DeleteComment { from, .. } => {
                format!("Deleted comment: {}", adf::plain(from))
            }
            Change::Field {
                field,
                name,
                from,
                to,
            } => fields::words(field, name, from, to),
            Change::Items {
                field,
                name,
                add,
                remove,
            } => {
                let some = |verb: &str, all: &[Value]| {
                    let names = all.iter().filter_map(|it| fields::one_line(field, it));
                    let names: Vec<String> = names.collect();
                    (!names.is_empty()).then(|| format!("{verb} {}", names.join(", ")))
                };
                let parts = [some("add", add), some("remove", remove)];
                let parts: Vec<String> = parts.into_iter().flatten().collect();
                format!("{name}: {}", parts.join("; "))
            }
            Change::Estimate {
                field, from, to, ..
            } => fields::words(field, "Estimate", &json!(from), &json!(to)),
            Change::OnBoard { on: true, .. } => "Moved to the board".into(),
            Change::OnBoard { on: false, .. } => "Moved to the backlog".into(),
            Change::Epic { colour, done } => {
                let colour = colour.as_ref().map(|(from, to)| {
                    format!("Colour: {} to {}", epics::words(from), epics::words(to))
                });
                let done = done.map(|done| match done {
                    true => "Marked as done".into(),
                    false => "Marked as not done".into(),
                });
                let parts: Vec<String> = [colour, done].into_iter().flatten().collect();
                parts.join("; ")
            }
            Change::Create(new) => {
                format!(
                    "New {}",
                    new.work_type["name"].as_str().unwrap_or("work item")
                )
            }
            Change::Link {
                kind,
                outward,
                other,
            } => format!("New link: {}", links::words(kind, *outward, other)),
            Change::Unlink {
                kind,
                outward,
                other,
                ..
            } => format!("Removed link: {}", links::words(kind, *outward, other)),
            Change::WebLink { id, title, .. } => match id {
                Some(_) => format!("Changed web link: {title}"),
                None => format!("New web link: {title}"),
            },
            Change::RemoveWebLink { title, .. } => format!("Removed web link: {title}"),
            Change::LogTime(entry) => format!("Logged time: {}", entry_words(&entry.json())),
            Change::EditTime { to, .. } => {
                format!("Changed logged time: {}", entry_words(&to.json()))
            }
            Change::RemoveTime { from, .. } => {
                format!("Removed logged time: {}", entry_words(from))
            }
            Change::Watch { person, on: true } => format!("New watcher: {}", person.name),
            Change::Watch { person, on: false } => format!("Removed watcher: {}", person.name),
            Change::Vote { on: true } => "Voted for it".into(),
            Change::Vote { on: false } => "Took a vote back".into(),
            Change::Share { to, .. } => format!("Shared with {}", people::names(to)),
            Change::AddFile { name, .. } => format!("New file: {name}"),
            Change::RemoveFile { name, .. } => format!("Deleted file: {name}"),
            Change::Move(to) => {
                let name = |value: &Value| value["name"].as_str().unwrap_or_default().to_string();
                format!("Move to {} as {}", name(&to.space), name(&to.work_type))
            }
            Change::Archive => "Archive".into(),
            Change::Restore => "Restore".into(),
            Change::Delete { subtasks } if subtasks.is_empty() => "Delete".into(),
            Change::Delete { subtasks } => format!("Delete with {}", lifecycle::keys(subtasks)),
        }
    }

    /// The new value of a field or colour and the one that Jira has, in words. For deleting, the
    /// sub-tasks that were named and those that are there. `None` for any other change.
    pub fn both(&self, theirs: &Value) -> Option<(String, String)> {
        if let Change::Delete { subtasks } = self {
            let theirs: Vec<_> = serde_json::from_value(theirs.clone()).unwrap_or_default();
            return Some((lifecycle::keys(subtasks), lifecycle::keys(&theirs)));
        }
        if let Change::Epic {
            colour: Some((_, to)),
            ..
        } = self
        {
            let theirs = theirs.as_str().unwrap_or_default();
            return Some((epics::words(to), epics::words(theirs)));
        }
        let (Change::Field { field, .. } | Change::Estimate { field, .. }) = self else {
            return None;
        };
        let (_, ours) = self.values()?;
        Some((
            fields::in_full(field, &ours),
            fields::in_full(field, theirs),
        ))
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
            Change::Field { from, to, .. } => Some((from.clone(), to.clone())),
            Change::Estimate { from, to, .. } => Some((json!(from), json!(to))),
            Change::Epic { colour, .. } => {
                let (from, to) = colour.as_ref()?;
                Some((json!(from), json!(to)))
            }
            Change::EditTime { from, to, .. } => Some((from.clone(), to.json())),
            Change::RemoveTime { from, .. } => Some((from.clone(), Value::Null)),
            Change::Action { .. }
            | Change::Rank { .. }
            | Change::AddComment { .. }
            | Change::AddNote { .. }
            | Change::Items { .. }
            | Change::OnBoard { .. }
            | Change::Create(_)
            | Change::Link { .. }
            | Change::Unlink { .. }
            | Change::WebLink { .. }
            | Change::RemoveWebLink { .. }
            | Change::LogTime(_)
            | Change::Watch { .. }
            | Change::Vote { .. }
            | Change::Share { .. }
            | Change::AddFile { .. }
            | Change::RemoveFile { .. }
            | Change::Move(_)
            | Change::Archive
            | Change::Restore
            | Change::Delete { .. } => None,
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
            Change::EditComment { from, .. }
            | Change::DeleteComment { from, .. }
            | Change::EditTime { from, .. }
            | Change::RemoveTime { from, .. } => {
                *from = value.clone();
            }
            Change::Field { from, .. } => *from = value.clone(),
            Change::Estimate { from, .. } => *from = value.as_f64(),
            Change::Epic { colour, .. } => {
                if let Some((from, _)) = colour {
                    *from = value.as_str().unwrap_or_default().into();
                }
            }
            Change::Delete { subtasks } => {
                *subtasks = serde_json::from_value(value.clone()).unwrap_or_default();
            }
            Change::Action { .. }
            | Change::Rank { .. }
            | Change::AddComment { .. }
            | Change::AddNote { .. }
            | Change::Items { .. }
            | Change::OnBoard { .. }
            | Change::Create(_)
            | Change::Link { .. }
            | Change::Unlink { .. }
            | Change::WebLink { .. }
            | Change::RemoveWebLink { .. }
            | Change::LogTime(_)
            | Change::Watch { .. }
            | Change::Vote { .. }
            | Change::Share { .. }
            | Change::AddFile { .. }
            | Change::RemoveFile { .. }
            | Change::Move(_)
            | Change::Archive
            | Change::Restore => {}
        }
    }

    /// Whether two of its values are equal, whatever else Jira says about them.
    fn is_same(&self, a: &Value, b: &Value) -> bool {
        match self {
            Change::Status { .. } => a["id"] == b["id"],
            Change::Assignee { .. } => a["accountId"] == b["accountId"],
            Change::Field { field, .. } | Change::Estimate { field, .. } => {
                fields::same(field, a, b)
            }
            Change::EditTime { .. } | Change::RemoveTime { .. } => time::same(a, b),
            // An epic without a colour has no value.
            Change::Epic { .. } => a.as_str().unwrap_or_default() == b.as_str().unwrap_or_default(),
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

    /// Whether it has a text that someone would hate to lose.
    pub fn is_text(&self) -> bool {
        match self {
            Change::EditComment { .. } => true,
            Change::EditTime { to, .. } => to.note.is_some(),
            Change::Field { field, to, .. } => fields::is_long(field, to),
            _ => false,
        }
    }

    /// Whether it is about something that someone writes, however short, and not chooses.
    fn is_written(&self) -> bool {
        match self {
            Change::EditComment { .. }
            | Change::DeleteComment { .. }
            | Change::EditTime { .. }
            | Change::RemoveTime { .. } => true,
            Change::Field { from, to, .. } => fields::is_written(from) || fields::is_written(to),
            _ => false,
        }
    }

    /// Whether it adds a comment, for whoever can read it.
    pub fn is_new_comment(&self) -> bool {
        matches!(self, Change::AddComment { .. } | Change::AddNote { .. })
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

    /// Whether it does something besides giving the new value.
    fn does_more(&self) -> bool {
        let sets_left = |to: &TimeEntry| matches!(to.left, Left::Set(_));
        self.is_filled_in() || matches!(self, Change::EditTime { to, .. } if sets_left(to))
    }

    /// Whether it says how something has to be, whatever it was. A later one of the same thing
    /// takes its place.
    fn is_wish(&self) -> bool {
        self.link().is_some()
            || self.is_web_link()
            || matches!(
                self,
                Change::Watch { .. }
                    | Change::Vote { .. }
                    | Change::OnBoard { .. }
                    | Change::Epic { colour: None, .. }
            )
    }

    /// Whether Jira does it as often as we ask, and shows nothing of it. So when one may have
    /// arrived, only the person can send it again.
    fn leaves_no_trace(&self) -> bool {
        matches!(self, Change::Action { .. } | Change::Share { .. })
    }

    fn has_form(&self) -> bool {
        match self {
            Change::Status { form, .. } | Change::Action { form, .. } => form.is_some(),
            _ => false,
        }
    }

    /// The field that it changes, unless that is a status or an assignee.
    fn field(&self) -> Option<&str> {
        match self {
            Change::Field { field, .. }
            | Change::Items { field, .. }
            | Change::Estimate { field, .. } => Some(field),
            _ => None,
        }
    }

    /// The edit that made what this changes, when Jira doesn't have that yet.
    fn made_by(&self) -> Option<i64> {
        match self {
            Change::EditComment { id, .. }
            | Change::DeleteComment { id, .. }
            | Change::Unlink { id, .. }
            | Change::EditTime { id, .. }
            | Change::RemoveTime { id, .. } => id.strip_prefix(OWN)?.parse().ok(),
            Change::WebLink { id, .. } => links::own_edit((*id)?),
            Change::RemoveWebLink { id, .. } => links::own_edit(*id),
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

impl Change {
    /// `item` is the work item that it changes, and `id` that of the edit.
    fn subject(&self, item: u64, id: i64) -> Subject {
        let edit = id;
        match self {
            Change::Status { .. } | Change::Action { .. } => Subject::Workflow(item),
            Change::Assignee { .. } => Subject::Assignee(item),
            Change::Rank { .. } => Subject::Ranks,
            Change::AddComment { .. } | Change::AddNote { .. } => Subject::NewComment(edit),
            Change::EditComment { id, .. } | Change::DeleteComment { id, .. } => {
                Subject::Comment(id.clone())
            }
            Change::Field { field, .. }
            | Change::Items { field, .. }
            | Change::Estimate { field, .. } => Subject::Field(item, field.clone()),
            Change::OnBoard { board, .. } => Subject::OnBoard(item, board.clone()),
            Change::Epic { colour: None, .. } => Subject::EpicDone(item),
            Change::Epic { .. } => Subject::EpicColour(item),
            Change::Create(_) => Subject::New(item),
            Change::Link {
                kind,
                outward,
                other,
            }
            | Change::Unlink {
                kind,
                outward,
                other,
                ..
            } => {
                let kind = kind["id"].as_str().unwrap_or_default().into();
                match outward {
                    true => Subject::Link(kind, item, other.id),
                    false => Subject::Link(kind, other.id, item),
                }
            }
            Change::WebLink { id, url, .. } => {
                let id = id.map_or_else(|| url.clone(), |id| id.to_string());
                Subject::WebLink(item, id)
            }
            Change::RemoveWebLink { id, .. } => Subject::WebLink(item, id.to_string()),
            Change::LogTime(_) => Subject::NewEntry(edit),
            Change::EditTime { id, .. } | Change::RemoveTime { id, .. } => {
                Subject::Entry(id.clone())
            }
            Change::Watch { person, .. } => Subject::Watch(item, person.id.clone()),
            Change::Vote { .. } => Subject::Vote(item),
            Change::Share { .. } => Subject::Share(edit),
            Change::AddFile { name, .. } => Subject::File(item, name.clone()),
            Change::RemoveFile { id, .. } => Subject::OldFile(id.clone()),
            Change::Archive | Change::Restore => Subject::Archived(item),
            Change::Move(_) => Subject::Moved(item),
            Change::Delete { .. } => Subject::Deleted(item),
        }
    }
}

impl Edit {
    fn subject(&self) -> Subject {
        self.change.subject(self.item, self.id)
    }

    /// What it goes to Jira in order with. Logged time counts down the time that is left, and a web
    /// link can be removed by its id and added again by its address, so there the order matters.
    fn queue(&self) -> Subject {
        match self.subject() {
            Subject::NewComment(_) if matches!(self.change, Change::AddNote { .. }) => {
                Subject::Notes(self.item)
            }
            Subject::NewEntry(_) | Subject::Entry(_) => Subject::Time(self.item),
            Subject::WebLink(item, _) => Subject::WebLinks(item),
            Subject::Field(item, field) if field == fields::REMAINING => Subject::Time(item),
            subject => subject,
        }
    }

    /// The keys of the work items that look different with it.
    fn keys(&self) -> Vec<String> {
        let other = self.change.link();
        let other = other.and_then(|(_, _, other)| other.shown["key"].as_str());
        let keys = [Some(&*self.key), other];
        keys.into_iter().flatten().map(String::from).collect()
    }

    fn is_create(&self) -> bool {
        matches!(self.change, Change::Create(_))
    }

    /// Whether Jira certainly doesn't have it.
    fn is_untouched(&self) -> bool {
        !matches!(self.state, EditState::Sending | EditState::Sent) && !self.may_have_arrived
    }

    pub(crate) fn is_refused(&self) -> bool {
        matches!(self.state, EditState::Refused { .. })
    }
}

/// Makes a work item look the way it will be when Jira has these edits of it, and those of other
/// work items that link to it.
fn apply(
    db: &Connection,
    item: &mut WorkItem,
    edits: &[Edit],
    me: &Person,
    work_time: &WorkTime,
) -> Result<(), StoreError> {
    for edit in edits.iter().filter(|edit| !edit.is_refused()) {
        if edit.item != item.id {
            // Its time of change stays, because its facts don't follow what others do.
            links::apply(db, item, edit)?;
            continue;
        }
        let made = jira_time(edit.made);
        if edit.made > item.updated {
            item.updated = edit.made;
            item.fields["updated"] = json!(made);
        }
        match &edit.change {
            Change::Status { to, .. } => {
                let category = |status: &Value| status["statusCategory"]["key"].clone();
                if category(&item.fields["status"]) != category(&to.json) {
                    item.fields["statuscategorychangedate"] = json!(made);
                }
                item.fields["status"] = to.json.clone();
            }
            // A new one is stored the way it looks. `Store::board_settings` has what is on a board.
            Change::Action { .. } | Change::Create(_) | Change::OnBoard { .. } => {}
            Change::Epic { colour, done } => {
                let colour = colour.as_ref().map(|(_, to)| &**to);
                epics::apply(db, item, colour, *done)?;
            }
            Change::Assignee { to: Some(to), .. } => item.fields["assignee"] = to.json(),
            Change::Assignee { to: None, .. } => {
                if let Some(fields) = item.fields.as_object_mut() {
                    fields.remove("assignee");
                }
            }
            Change::Rank { field, shown, .. } => item.fields[field.as_str()] = json!(shown),
            Change::AddComment { body, reply_to, .. } => change_comments(item, |comments| {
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
                        "id": format!("{OWN}{}", edit.id), "body": body,
                        "author": me.json(), "updateAuthor": me.json(),
                        "created": made, "updated": made, "jsdPublic": true, "parentId": reply_to,
                    }));
                }
            }),
            Change::AddNote { text } => change_comments(item, |comments| {
                let was_there = |id: &Value| {
                    let mut there = edit.there.iter().flatten();
                    there.any(|it| id == it.as_str())
                };
                // It arrived, and we don't know that yet.
                let is_here = comments.iter().any(|comment| {
                    edit.there.is_some()
                        && comment["author"]["accountId"] == *me.id
                        && !was_there(&comment["id"])
                        && service::is_the_note(&comment["body"], text)
                });
                if !is_here {
                    comments.push(json!({
                        "id": format!("{OWN}{}", edit.id), "body": service::as_document(text),
                        "author": me.json(), "updateAuthor": me.json(),
                        "created": made, "updated": made, "jsdPublic": false,
                    }));
                }
            }),
            Change::EditComment { id, to, .. } => change_comments(item, |comments| {
                for comment in comments.iter_mut().filter(|comment| comment["id"] == **id) {
                    comment["body"] = to.clone();
                    comment["updated"] = json!(made);
                }
            }),
            Change::DeleteComment { id, .. } => {
                change_comments(item, |comments| {
                    comments.retain(|comment| comment["id"] != **id);
                });
            }
            Change::Field {
                field, from, to, ..
            } => fields::put(db, &mut item.fields, field, from, to, work_time)?,
            Change::Items {
                field, add, remove, ..
            } => fields::put_items(&mut item.fields, field, add, remove),
            Change::Estimate {
                field, from, to, ..
            } => {
                let (from, to) = (json!(from), json!(to));
                fields::put(db, &mut item.fields, field, &from, &to, work_time)?;
            }
            Change::Link { .. } | Change::Unlink { .. } => links::apply(db, item, edit)?,
            // These aren't part of the work item. `Store::web_links` has them.
            Change::WebLink { .. } | Change::RemoveWebLink { .. } => {}
            Change::LogTime(_) | Change::EditTime { .. } | Change::RemoveTime { .. } => {
                time::apply(item, edit, me, work_time);
            }
            Change::Watch { .. } | Change::Vote { .. } => people::apply(item, edit, me),
            Change::Share { .. } => {}
            Change::AddFile { .. } => change_files(item, |all| {
                // It arrived, and we don't know that yet.
                if !all.iter().any(|it| files::is_the_file(it, edit, &me.id)) {
                    all.extend(files::as_attachment(edit, me, &made));
                }
            }),
            Change::RemoveFile { id, .. } => {
                change_files(item, |all| all.retain(|it| it["id"] != **id));
            }
            Change::Move(_) | Change::Archive | Change::Restore | Change::Delete { .. } => {
                lifecycle::apply(db, item, edit)?;
            }
        }
    }
    Ok(())
}

fn change_files(item: &mut WorkItem, change: impl FnOnce(&mut Vec<Value>)) {
    let mut all = match item.fields["attachment"].take() {
        Value::Array(all) => all,
        _ => Vec::new(),
    };
    change(&mut all);
    item.fields["attachment"] = json!(all);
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
