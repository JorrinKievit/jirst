//! What others did to the work of this person: worked out when sync saves a newer version of a work
//! item or its history, and kept with whether it was read.

#[cfg(test)]
mod tests;

use std::{
    cell::LazyCell,
    collections::{BTreeMap, HashSet},
    fmt,
    sync::LazyLock,
};

use chrono::{DateTime, Datelike, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    adf,
    agents::{
        self, State,
        sync::{CAUGHT_UP, known_agents},
    },
    duration,
    edits::{Change, Edit, EditState, Person, edits_of, is_new},
    facts,
    log::{Entry, Fields, Logged, entries_of, ids_in},
    model::{RefKind, WorkItem},
    store::{MY_ID, Store, StoreError, read_setting, read_work_time, work_item_in_jira},
    sync::{FIRST_COPY_DONE, SPACES},
    wiki::notices::News,
};

/// The setting with the [`Wishes`], as JSON.
const WISHES: &str = "app.notifications";
pub(crate) const KEPT_FOR: TimeDelta = TimeDelta::days(90);
const MOST: i64 = 5_000;
/// How much of a comment a notice has. The list shows two lines.
const WORDS: usize = 300;

/// Whether changes of this person count too, for trying it on a site with one account.
static OWN_CHANGES: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("JIRST_OWN_CHANGES").is_some_and(|it| it == "1"));

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoticeKind {
    Assigned,
    /// In a comment, by its id, or in the description.
    Mentioned {
        comment: Option<String>,
    },
    Commented {
        comment: String,
    },
    Status,
    /// Any other field.
    Changed,
    Attached,
    Unassigned,
    /// An agent that this person started finished, failed or needs them.
    Agent {
        session: String,
    },
    /// On a page or blog post of Confluence.
    Page(News),
}

/// What a notice is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Item(u64),
    /// Or a blog post.
    Page(u64),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Notice {
    /// The same for the same change, however often sync sees it.
    pub id: String,
    /// The id of the work item or page, see [`Notice::subject`].
    pub item: u64,
    pub kind: NoticeKind,
    /// `None` when Jira doesn't say who it was.
    pub by: Option<Person>,
    pub at: DateTime<Utc>,
    /// What comes after the name, such as "changed the status to Done", or the start of a comment.
    /// A mention in the description is a sentence without a name.
    pub words: String,
    /// It asks for attention. The others are about work that this person follows.
    pub direct: bool,
    pub read: bool,
}

impl Notice {
    pub fn subject(&self) -> Subject {
        match self.kind {
            NoticeKind::Page(_) => Subject::Page(self.item),
            _ => Subject::Item(self.item),
        }
    }
}

/// Without names and words, so Jira content can't end up in a log.
impl fmt::Debug for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Notice({} on {} at {})", self.id, self.item, self.at)
    }
}

/// The notices about one work item or page, the newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub item: u64,
    pub notices: Vec<Notice>,
    pub unread: usize,
}

impl Group {
    pub fn subject(&self) -> Subject {
        self.notices
            .first()
            .map_or(Subject::Item(self.item), Notice::subject)
    }
}

/// Which notices to list. The default is all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Which {
    pub direct: Option<bool>,
    pub unread_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wish {
    ListAndDesktop,
    List,
    Nothing,
}

/// What someone wants to be told. Only direct notices go to the desktop, whatever this says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    pub assigned: Wish,
    pub mentioned: Wish,
    pub commented: Wish,
    pub status: Wish,
    pub changed: Wish,
    pub attached: Wish,
    pub unassigned: Wish,
    pub agents: Wish,
    /// Whether the desktop shows the summary and the text of a comment.
    pub details: bool,
    /// What someone chose for one space, by its id. Of these, only the wishes per kind count.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub spaces: BTreeMap<String, Wishes>,
}

impl Default for Wishes {
    fn default() -> Wishes {
        Wishes {
            assigned: Wish::ListAndDesktop,
            mentioned: Wish::ListAndDesktop,
            commented: Wish::ListAndDesktop,
            status: Wish::List,
            changed: Wish::List,
            attached: Wish::List,
            unassigned: Wish::List,
            agents: Wish::ListAndDesktop,
            details: true,
            spaces: BTreeMap::new(),
        }
    }
}

impl Wishes {
    /// What counts in this space.
    pub fn in_space(&self, space: Option<&str>) -> &Wishes {
        space.and_then(|id| self.spaces.get(id)).unwrap_or(self)
    }

    /// The choices of this space, which start as those of all spaces.
    pub fn own(&mut self, space: &str) -> &mut Wishes {
        let all = Wishes {
            spaces: BTreeMap::new(),
            ..self.clone()
        };
        self.spaces.entry(space.into()).or_insert(all)
    }

    pub fn of(&self, kind: &NoticeKind) -> Wish {
        match kind {
            NoticeKind::Assigned => self.assigned,
            NoticeKind::Mentioned { .. } => self.mentioned,
            NoticeKind::Commented { .. } => self.commented,
            NoticeKind::Status => self.status,
            NoticeKind::Changed => self.changed,
            NoticeKind::Attached => self.attached,
            NoticeKind::Unassigned => self.unassigned,
            NoticeKind::Agent { .. } => self.agents,
            // Those have wishes of their own, see `wiki::notices::Wishes`.
            NoticeKind::Page(_) => Wish::Nothing,
        }
    }

    /// Whether this one gets a message on the desktop. `space` is the id of where its work item is.
    pub fn on_desktop(&self, notice: &Notice, space: Option<&str>) -> bool {
        let wish = self.in_space(space).of(&notice.kind);
        notice.direct && !notice.read && wish == Wish::ListAndDesktop
    }

    fn load(db: &Connection) -> Result<Wishes, StoreError> {
        let json = read_setting(db, WISHES)?;
        let wishes = json.and_then(|json| serde_json::from_str(&json).ok());
        Ok(wishes.unwrap_or_default())
    }
}

/// Who it is for.
struct Reader<'a> {
    me: &'a str,
    /// Nothing from before this counts.
    since: DateTime<Utc>,
    /// Changes of this person count too.
    own: bool,
}

fn is(item: &WorkItem, field: &str, person: &str) -> bool {
    item.fields[field]["accountId"] == *person
}

fn watches(item: &WorkItem) -> bool {
    item.fields["watches"]["isWatching"] == true
}

/// Whether someone wants to know what others do to it.
fn is_followed(item: &WorkItem, me: &str) -> bool {
    is(item, "assignee", me) || is(item, "reporter", me) || watches(item)
}

/// Whether a document mentions someone, wherever in it.
pub(crate) fn mentions(document: &Value, person: &str) -> bool {
    let is_it = document["type"] == "mention" && document["attrs"]["id"] == *person;
    is_it || adf::content(document).iter().any(|it| mentions(it, person))
}

pub(crate) fn comments(item: &WorkItem) -> impl Iterator<Item = &Value> {
    let all = item.fields["comment"]["comments"].as_array();
    all.into_iter().flatten()
}

pub(crate) fn start_of(document: &Value) -> String {
    let text = adf::plain(document);
    match text.char_indices().nth(WORDS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

impl Reader<'_> {
    fn is_by_other(&self, by: Option<&Person>) -> bool {
        self.own || by.is_none_or(|by| by.id != self.me)
    }

    /// What the texts of two versions of a work item tell. `before` is `None` when it wasn't in the
    /// copy. `wrote` says that this person wrote the mention in the description in Jirst.
    fn told_by_texts(
        &self,
        before: Option<&WorkItem>,
        after: &WorkItem,
        wrote: bool,
    ) -> Vec<Notice> {
        let mut all = Vec::new();
        let is_mine = is(after, "assignee", self.me) || is(after, "reporter", self.me);
        for comment in comments(after) {
            let Some(id) = comment["id"].as_str() else {
                continue;
            };
            let old = before.and_then(|it| comments(it).find(|it| it["id"] == *id));
            let has_mention = mentions(&comment["body"], self.me);
            // Someone who corrects a comment tells nothing new, unless they add a mention.
            let is_news = match old {
                Some(old) => has_mention && !mentions(&old["body"], self.me),
                None => has_mention || is_followed(after, self.me),
            };
            let (at, by) = match old {
                Some(_) => (&comment["updated"], &comment["updateAuthor"]),
                None => (&comment["created"], &comment["author"]),
            };
            let by = Person::of(by).or_else(|| Person::of(&comment["author"]));
            let Some(at) = at.as_str().and_then(facts::time) else {
                continue;
            };
            if !is_news || at <= self.since || !self.is_by_other(by.as_ref()) {
                continue;
            }
            let comment_id = id.to_string();
            let (id, kind) = match has_mention {
                true => (
                    format!("mention:{id}"),
                    NoticeKind::Mentioned {
                        comment: Some(comment_id),
                    },
                ),
                false => (
                    format!("comment:{id}"),
                    NoticeKind::Commented {
                        comment: comment_id,
                    },
                ),
            };
            all.push(Notice {
                id,
                item: after.id,
                kind,
                by,
                at,
                words: start_of(&comment["body"]),
                direct: has_mention || is_mine,
                read: false,
            });
        }

        let text = &after.fields["description"];
        let at = match before {
            Some(before) if mentions(&before.fields["description"], self.me) => None,
            Some(_) => Some(after.updated),
            // Whoever made a work item wrote its description.
            None if !self.own && is(after, "creator", self.me) => None,
            None => created(after),
        };
        if let Some(at) = at.filter(|at| *at > self.since)
            && mentions(text, self.me)
            && (self.own || !wrote)
        {
            let hash = Sha256::digest(text.to_string());
            let hash: String = hash[..8].iter().map(|it| format!("{it:02x}")).collect();
            all.push(Notice {
                id: format!("text:{}:{hash}", after.id),
                item: after.id,
                kind: NoticeKind::Mentioned { comment: None },
                by: None,
                at,
                words: "You were mentioned in the description".into(),
                direct: true,
                read: false,
            });
        }
        all
    }

    /// What the agents that this person started tell. It goes by the session, because Jira doesn't
    /// count what an agent does as a change of the work item.
    fn told_by_agents(
        &self,
        before: Option<&WorkItem>,
        after: &WorkItem,
        name: impl Fn(&str) -> String,
    ) -> Vec<Notice> {
        let old = before.map(agents::of).unwrap_or_default();
        let mut all = agents::of(after);
        all.retain(|it| {
            let is_mine = it.by.as_deref() == Some(self.me);
            let was = old.iter().find(|old| old.id == it.id);
            is_mine && it.changed > self.since && was.is_none_or(|was| was.changed < it.changed)
        });
        let told = all.into_iter().filter_map(|it| {
            let words = match it.state {
                State::Working => return None,
                State::NeedsInput => "needs input",
                State::Finished => "finished",
                State::Failed => "failed",
            };
            Some(Notice {
                // It can need input more than once.
                id: format!("agent:{}:{}", it.id, it.changed.timestamp_millis()),
                item: after.id,
                kind: NoticeKind::Agent {
                    session: (*it.id).into(),
                },
                by: Some(Person {
                    id: (*it.agent).into(),
                    name: name(&it.agent),
                    email: None,
                }),
                at: it.changed,
                words: words.into(),
                direct: true,
                read: false,
            })
        });
        told.collect()
    }

    /// What the history of a work item tells. `last` is when it was updated in the version for
    /// which this was done last, and `None` when it wasn't in the copy. `name` gives what an id
    /// is called.
    fn told_by_log(
        &self,
        after: &WorkItem,
        entries: &[Entry],
        last: Option<DateTime<Utc>>,
        name: &dyn Fn(&Logged, &str) -> Option<String>,
    ) -> Vec<Notice> {
        let is_assigned = |entry: &&Entry| entry.field == Logged::Assignee;
        let to_me = |entry: &Entry| entry.to.as_deref() == Some(self.me);
        let from_me = |entry: &Entry| entry.from.as_deref() == Some(self.me);
        let is_mine = is(after, "assignee", self.me);
        let notice = |id: String, kind, by, at, words, direct| Notice {
            id,
            item: after.id,
            kind,
            by,
            at,
            words,
            direct,
            read: false,
        };
        // The history can be newer than this version. The rest comes with the next one, because only
        // that says whose it is then.
        let entries: Vec<&Entry> = entries.iter().filter(|it| it.at <= after.updated).collect();
        let mut all = Vec::new();
        if last.is_none() && is_mine && !entries.iter().any(is_assigned) {
            // It was made like that, and that isn't in its history.
            let creator = Person::of(&after.fields["creator"]);
            if let Some(at) = created(after).filter(|at| *at > self.since)
                && self.is_by_other(creator.as_ref())
            {
                let id = format!("new:{}", after.id);
                let words = "assigned this to you".into();
                all.push(notice(id, NoticeKind::Assigned, creator, at, words, true));
            }
        }

        let from = last.map_or(self.since, |last| last.max(self.since));
        let mut new = entries;
        new.retain(|it| it.at > from);
        // Only what is true now: work that came and went again isn't news.
        let moves = || new.iter().copied().filter(is_assigned);
        let came = moves().rfind(|it| is_mine && to_me(it));
        let was_mine = last.is_some() && moves().next().is_some_and(from_me);
        let went = moves().rfind(|it| was_mine && !is_mine && from_me(it));
        let (came, went) = (came.map(|it| it.id), went.map(|it| (it.id, it.at)));
        if !is_followed(after, self.me) {
            // What happened after someone took it away is no longer about this person.
            new.retain(|it| went.is_some_and(|(id, at)| (it.at, it.id) <= (at, id)));
        }
        for change in new.chunk_by(|a, b| a.id == b.id) {
            let (id, at) = (change[0].id, change[0].at);
            let by = change[0].by.as_deref().cloned();
            if !self.is_by_other(by.as_ref()) {
                continue;
            }
            let mut add = |part: &str, kind, words, direct| {
                let id = format!("log:{id}:{part}");
                all.push(notice(id, kind, by.clone(), at, words, direct));
            };
            if came == Some(id) {
                let words = "assigned this to you".into();
                add("assigned", NoticeKind::Assigned, words, true);
            }
            if went.is_some_and(|went| went.0 == id) {
                let to = change.iter().find(|it| is_assigned(it) && from_me(it));
                let to = to.and_then(|it| it.to.as_deref());
                let to = to.map(|to| name(&Logged::Assignee, to));
                let words = match to {
                    Some(Some(to)) => format!("assigned this to {to}"),
                    Some(None) => "assigned this to someone else".into(),
                    None => "took this off your list".into(),
                };
                add("unassigned", NoticeKind::Unassigned, words, false);
            }
            if last.is_none() {
                // The rest is from before this person had anything to do with it.
                continue;
            }
            if let Some(words) = moved(change, name) {
                add("status", NoticeKind::Status, words, false);
            }
            if let Some(words) = attached(change, name) {
                add("attached", NoticeKind::Attached, words, false);
            }
            let rest = others(change).filter(|it| match it.field {
                Logged::Assignee => !to_me(it) && went.is_none_or(|went| went.0 != id),
                _ => true,
            });
            let rest: Vec<&Entry> = rest.collect();
            if !rest.is_empty() {
                add(
                    "changed",
                    NoticeKind::Changed,
                    changed(&rest, at, name),
                    false,
                );
            }
        }
        all
    }
}

fn created(item: &WorkItem) -> Option<DateTime<Utc>> {
    item.fields["created"].as_str().and_then(facts::time)
}

/// "a, b and c".
fn list(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What a change says about the status.
fn moved(change: &[&Entry], name: &dyn Fn(&Logged, &str) -> Option<String>) -> Option<String> {
    let entry = change.iter().rfind(|it| it.field == Logged::Status)?;
    let to = entry.to.as_deref().and_then(|to| name(&entry.field, to));
    Some(match to {
        Some(to) => format!("changed the status to {to}"),
        None => "changed the status".into(),
    })
}

/// The files that someone added in a change.
fn attached(change: &[&Entry], name: &dyn Fn(&Logged, &str) -> Option<String>) -> Option<String> {
    let is_added = |it: &&&Entry| it.field == Logged::Attachment && it.to.is_some();
    let files = change.iter().filter(is_added);
    let files: Vec<Option<String>> = files
        .map(|it| it.to.as_deref().and_then(|id| name(&it.field, id)))
        .collect();
    if files.is_empty() {
        return None;
    }
    let names: Option<Vec<String>> = files.iter().cloned().collect();
    Some(match names {
        Some(names) => format!("attached {}", list(&names)),
        None if files.len() == 1 => "attached a file".into(),
        None => format!("attached {} files", files.len()),
    })
}

/// What else is in a change, for [`changed`].
fn others<'a>(change: &[&'a Entry]) -> impl Iterator<Item = &'a Entry> {
    let has = |field: Logged| change.iter().any(|it| it.field == field);
    change.iter().copied().filter(move |it| match it.field {
        Logged::Status | Logged::Child | Logged::TimeSpent => false,
        // Those follow from the status and from logging time.
        Logged::Resolution => !has(Logged::Status),
        Logged::TimeLeft => !has(Logged::TimeSpent),
        Logged::Attachment => it.to.is_none(),
        _ => true,
    })
}

/// Everything that someone did in one change.
fn all_words(change: &[&Entry], name: &dyn Fn(&Logged, &str) -> Option<String>) -> String {
    let mut parts: Vec<String> = moved(change, name).into_iter().collect();
    parts.extend(attached(change, name));
    let rest: Vec<&Entry> = others(change).collect();
    if let Some(first) = rest.first() {
        parts.push(changed(&rest, first.at, name));
    }
    for entry in change {
        parts.extend(match (&entry.field, &entry.to) {
            (Logged::Child, Some(_)) => Some("added a child item".to_string()),
            (Logged::Child, None) => Some("removed a child item".into()),
            (Logged::TimeSpent, _) => Some("logged time".into()),
            _ => None,
        });
    }
    list(&parts)
}

/// Such as "changed priority to High and due date to 3 Jan".
fn changed(
    entries: &[&Entry],
    at: DateTime<Utc>,
    name: &dyn Fn(&Logged, &str) -> Option<String>,
) -> String {
    let (mut fields, mut others) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for entry in entries {
        if !seen.insert(&entry.field) {
            continue;
        }
        let same = || entries.iter().filter(|it| it.field == entry.field);
        let to: Vec<&str> = same().filter_map(|it| it.to.as_deref()).collect();
        let field = match &entry.field {
            Logged::Flag => {
                others.push(match to.is_empty() {
                    true => "removed the flag".to_string(),
                    false => "added a flag".into(),
                });
                continue;
            }
            Logged::Attachment => {
                others.push(match same().count() {
                    1 => "removed an attachment".into(),
                    count => format!("removed {count} attachments"),
                });
                continue;
            }
            Logged::Status => "status",
            Logged::Resolution => "resolution",
            Logged::Sprint => "sprint",
            Logged::Estimate(_) => "estimate",
            Logged::OriginalTime => "original estimate",
            Logged::TimeLeft => "remaining estimate",
            Logged::TimeSpent => "time spent",
            Logged::FixVersions => "fix version",
            Logged::Child => "child item",
            Logged::Assignee => "assignee",
            Logged::Priority => "priority",
            Logged::DueDate => "due date",
            Logged::WorkType => "work type",
            Logged::Summary => "summary",
            Logged::Components => "component",
            Logged::Labels => "labels",
            Logged::Space => "space",
            Logged::Description => "description",
        };
        let values: Vec<String> = match &entry.field {
            // The whole list is in both.
            Logged::Sprint => {
                let was: Vec<&str> = ids_in(entry.from.as_deref()).collect();
                let new = ids_in(entry.to.as_deref());
                let new = new.filter(|id| !was.contains(id));
                new.filter_map(|id| name(&entry.field, id)).collect()
            }
            Logged::DueDate => {
                let dates = to.iter().filter_map(|to| facts::date(to));
                let text = dates.map(|date| match date.year() == at.year() {
                    true => date.format("%-d %b").to_string(),
                    false => date.format("%-d %b %Y").to_string(),
                });
                text.collect()
            }
            Logged::Summary => to.iter().map(|to| format!("\"{to}\"")).collect(),
            Logged::Labels => to.iter().map(|to| to.replace(' ', ", ")).collect(),
            Logged::Estimate(_) => {
                let number = |to: &&str| to.strip_suffix(".0").unwrap_or(to).to_string();
                to.iter().map(number).collect()
            }
            field => to.iter().filter_map(|to| name(field, to)).collect(),
        };
        // Of these, one that went can leave others. And nobody knows what a description became.
        let is_list = matches!(
            entry.field,
            Logged::Sprint | Logged::FixVersions | Logged::Components | Logged::Description
        );
        fields.push(match values.is_empty() {
            false => format!("{field} to {}", list(&values)),
            true if to.is_empty() && !is_list => format!("{field} to none"),
            true => field.into(),
        });
    }
    if !fields.is_empty() {
        others.insert(0, format!("changed {}", list(&fields)));
    }
    list(&others)
}

/// What an id in the history of a work item with these fields is called now.
fn name_of<'i>(
    db: &Connection,
    fields: impl Fn() -> Option<&'i Value>,
    field: &Logged,
    id: &str,
) -> Option<String> {
    let find = |sql: &str, values: &[&str]| -> Option<String> {
        let mut query = db.prepare_cached(sql).ok()?;
        let values = rusqlite::params_from_iter(values);
        query.query_row(values, |row| row.get(0)).ok()
    };
    let text = |value: &Value| value.as_str().map(String::from);
    let kind = match field {
        Logged::Status => RefKind::Status,
        Logged::Priority => RefKind::Priority,
        Logged::WorkType => RefKind::WorkType,
        Logged::Space => RefKind::Space,
        Logged::FixVersions => RefKind::Version,
        Logged::Components => RefKind::Component,
        Logged::Sprint => RefKind::Sprint,
        Logged::OriginalTime | Logged::TimeLeft => {
            let time = read_work_time(db).ok()?;
            return Some(duration::write(id.parse().ok()?, &time));
        }
        Logged::Assignee => {
            let now = &fields()?["assignee"];
            return match now["accountId"] == *id {
                true => text(&now["displayName"]),
                false => find("SELECT name FROM person WHERE id = ?1", &[id]),
            };
        }
        Logged::Resolution => {
            let now = &fields()?["resolution"];
            return text(&now["name"]).filter(|_| now["id"] == *id);
        }
        Logged::Attachment => {
            let mut all = fields()?["attachment"].as_array().into_iter().flatten();
            return text(&all.find(|it| it["id"] == *id)?["filename"]);
        }
        _ => return None,
    };
    let sql = "SELECT name FROM reference WHERE kind = ?1 AND id = ?2";
    find(sql, &[kind.name(), id])
}

/// The id of the space that it is in.
fn space_of(item: &WorkItem) -> Option<&str> {
    item.fields["project"]["id"].as_str()
}

/// The account that is signed in, and since when changes in this space count. `None` when they
/// don't yet, or not for a work item that Jira doesn't have.
fn reader(db: &Connection, item: &WorkItem) -> Result<Option<(String, DateTime<Utc>)>, StoreError> {
    let Some(space) = space_of(item).filter(|_| !is_new(item.id)) else {
        return Ok(None);
    };
    // What was in the last version of a work item that went isn't news when it comes back.
    let sql = "SELECT max(at, ifnull((SELECT at FROM notice_gone WHERE item = ?2), 0))
               FROM notice_since WHERE space = ?1";
    let mut query = db.prepare_cached(sql)?;
    let since: Option<i64> = query
        .query_row(params![space, item.id as i64], |row| row.get(0))
        .optional()?;
    let since = since.and_then(DateTime::from_timestamp_millis);
    Ok(Option::zip(read_setting(db, MY_ID)?, since))
}

/// Before a version from Jira is saved: works out what its texts tell, and has sync fetch the
/// history that the rest comes from. `sent` are the edits that are in it and gone from the copy.
pub(crate) fn on_version(
    change: &Transaction,
    after: &WorkItem,
    sent: &[Edit],
) -> Result<(), StoreError> {
    let Some((me, since)) = reader(change, after)? else {
        return Ok(());
    };
    let before = match work_item_in_jira(change, after.id) {
        Err(StoreError::Damaged) => None,
        before => before?,
    };
    if before.as_ref() == Some(after) {
        return Ok(());
    }
    let me = &*me;
    let mentions_me = |edit: &Edit| match &edit.change {
        Change::Field { field, to, .. } => field == "description" && mentions(to, me),
        _ => false,
    };
    let is_out = |edit: &Edit| {
        let state = &edit.state;
        edit.may_have_arrived || matches!(state, EditState::Sending | EditState::Sent)
    };
    let wrote = sent.iter().any(mentions_me)
        || edits_of(change, after.id)?
            .iter()
            .any(|edit| is_out(edit) && mentions_me(edit));
    let reader = Reader {
        me,
        since,
        own: *OWN_CHANGES,
    };
    let mut told = reader.told_by_texts(before.as_ref(), after, wrote);
    // Until sync caught up, it can't tell what is new from what an older Jirst didn't notice.
    if !agents::of(after).is_empty() && read_setting(change, CAUGHT_UP)?.is_some() {
        let known = known_agents(change)?;
        told.extend(reader.told_by_agents(before.as_ref(), after, |id| known.name_of(id)));
    }
    keep(change, space_of(after), &told)?;

    let id = after.id as i64;
    let was = before.as_ref().map(|it| it.updated.timestamp_millis());
    let sql = "SELECT updated FROM notice_state WHERE item = ?1";
    let done: Option<Option<i64>> = change
        .prepare_cached(sql)?
        .query_row([id], |row| row.get(0))
        .optional()?;
    if done.is_none() && was == Some(after.updated.timestamp_millis()) {
        // Such as what an agent did. Its history has nothing new.
        return Ok(());
    }
    let was_mine = before.as_ref().is_some_and(|it| is(it, "assignee", me));
    // An earlier version still waits for its history, and that can say that it was taken away.
    let waits = done.is_some_and(|done| done != was);
    if !is_followed(after, me) && !was_mine && !waits {
        let sql = "DELETE FROM notice_state WHERE item = ?1";
        change.prepare_cached(sql)?.execute([id])?;
        return Ok(());
    }
    let sql = "INSERT OR IGNORE INTO notice_state (item, updated) VALUES (?1, ?2)";
    change.prepare_cached(sql)?.execute(params![id, was])?;
    let is_same = |it: &WorkItem| it.fields["description"] == after.fields["description"];
    if before.as_ref().is_some_and(|it| !is_same(it)) {
        // Only the history knows who did that.
        let sql = "UPDATE notice_state SET has_new_text = 1 WHERE item = ?1";
        change.prepare_cached(sql)?.execute([id])?;
    }
    want_history(change, id)
}

fn want_history(change: &Transaction, item: i64) -> Result<(), StoreError> {
    let sql = "INSERT OR IGNORE INTO log_wanted (item) VALUES (?1)";
    change.prepare_cached(sql)?.execute([item])?;
    Ok(())
}

/// After histories were saved: works out what they tell about the work items for which both sets are
/// in, and who changed the description if someone did.
pub(crate) fn on_history(
    change: &Transaction,
    fields: &Fields,
    items: impl Iterator<Item = u64>,
) -> Result<(), StoreError> {
    let (first, second) = (fields.first(), fields.second());
    let mut ready = Vec::new();
    for item in items {
        let sql = "SELECT notice_state.updated, log_state.fields,
                       log_state.updated = work_item.updated, has_new_text
                   FROM notice_state JOIN work_item ON id = notice_state.item
                   JOIN log_state ON log_state.item = id
                   WHERE id = ?1 AND notice_state.updated IS NOT work_item.updated";
        let row = change
            .prepare_cached(sql)?
            .query_row([item as i64], |row| {
                let known = row.get::<_, String>(1)?;
                Ok((row.get(0)?, known, row.get(2)?, row.get::<_, bool>(3)?))
            })
            .optional()?;
        let Some((last, known, is_of_now, has_new_text)) = row else {
            continue;
        };
        let known: HashSet<String> =
            serde_json::from_str(&known).map_err(|_| StoreError::Damaged)?;
        let has = |fields: &[String]| fields.iter().all(|it| known.contains(it));
        if !has(&second) {
            // It was here, and went when the history had to be asked again.
            want_history(change, item as i64)?;
        } else if is_of_now && has(&first) && (!has_new_text || has(&Fields::texts())) {
            let last: Option<i64> = last;
            ready.push((item, last.and_then(DateTime::from_timestamp_millis)));
        }
    }
    if ready.is_empty() {
        return Ok(());
    }
    let ids: Vec<u64> = ready.iter().map(|(item, _)| *item).collect();
    let logs = entries_of(change, fields, &ids)?;
    for ((id, last), (_, entries)) in ready.into_iter().zip(logs) {
        let item = match work_item_in_jira(change, id) {
            Err(StoreError::Damaged) => None,
            item => item?,
        };
        let Some(item) = item else { continue };
        let mut is_followed = false;
        if let Some((me, since)) = reader(change, &item)? {
            let reader = Reader {
                me: &me,
                since,
                own: *OWN_CHANGES,
            };
            let name = |field: &Logged, id: &str| name_of(change, || Some(&item.fields), field, id);
            let told = reader.told_by_log(&item, &entries, last, &name);
            keep(change, space_of(&item), &told)?;
            is_followed = self::is_followed(&item, &me);
        }
        let id = id as i64;
        if is_followed {
            let sql = "UPDATE notice_state SET updated = ?2, has_new_text = 0 WHERE item = ?1";
            let updated = item.updated.timestamp_millis();
            change.prepare_cached(sql)?.execute([id, updated])?;
        } else {
            let sql = "DELETE FROM notice_state WHERE item = ?1";
            change.prepare_cached(sql)?.execute([id])?;
        }
    }
    Ok(())
}

/// Stores the ones that someone wants in this space. One that is here already stays as it is.
fn keep(change: &Connection, space: Option<&str>, all: &[Notice]) -> Result<(), StoreError> {
    if all.is_empty() {
        return Ok(());
    }
    let wishes = Wishes::load(change)?;
    let wishes = wishes.in_space(space);
    for notice in all {
        let sql = "SELECT 1 FROM muted WHERE item = ?1";
        let is_muted = !matches!(notice.kind, NoticeKind::Mentioned { .. })
            && change.prepare_cached(sql)?.exists([notice.item as i64])?;
        if is_muted || wishes.of(&notice.kind) == Wish::Nothing {
            continue;
        }
        let sql = "INSERT OR IGNORE INTO notice
                       (id, item, kind, person, at, words, direct, read, told)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)";
        let person = notice.by.as_ref().map(|by| json!([by.id, by.name]));
        change.prepare_cached(sql)?.execute(params![
            notice.id,
            notice.item as i64,
            serde_json::to_string(&notice.kind).map_err(|_| StoreError::Damaged)?,
            person.map(|it| it.to_string()),
            notice.at.timestamp_millis(),
            notice.words,
            notice.direct,
            notice.read,
        ])?;
    }
    Ok(())
}

/// The spaces that are copied now get notices from this moment on, and those that had them already
/// keep theirs. One that isn't on the list any more starts again if it comes back.
pub(crate) fn start_notices(db: &Connection, now: DateTime<Utc>) -> Result<(), StoreError> {
    if read_setting(db, FIRST_COPY_DONE)?.is_none() {
        return Ok(());
    }
    let chosen = read_setting(db, SPACES)?;
    let copied = "SELECT id FROM reference WHERE kind = 'space'
                  AND (?1 IS NULL OR id IN (SELECT value FROM json_each(?1)))";
    let sql = format!("DELETE FROM notice_since WHERE space NOT IN ({copied})");
    db.execute(&sql, [&chosen])?;
    let sql =
        format!("INSERT OR IGNORE INTO notice_since (space, at) SELECT id, ?2 FROM ({copied})");
    db.execute(&sql, params![chosen, now.timestamp_millis()])?;
    Ok(())
}

const COLUMNS: &str = "notice.id, notice.item, kind, person, at, words, direct, read";

fn read_notice(row: &Row) -> Result<Notice, StoreError> {
    let person: Option<String> = row.get(3)?;
    let person = person.map(|json| serde_json::from_str::<(String, String)>(&json));
    let person = person.transpose().map_err(|_| StoreError::Damaged)?;
    let kind: String = row.get(2)?;
    Ok(Notice {
        id: row.get(0)?,
        item: row.get::<_, i64>(1)? as u64,
        kind: serde_json::from_str(&kind).map_err(|_| StoreError::Damaged)?,
        by: person.map(|(id, name)| Person {
            id,
            name,
            email: None,
        }),
        at: DateTime::from_timestamp_millis(row.get(4)?).ok_or(StoreError::Damaged)?,
        words: row.get(5)?,
        direct: row.get(6)?,
        read: row.get(7)?,
    })
}

/// The notices of one side. Jira and Confluence each keep theirs in their own copy, in tables that
/// are the same.
pub trait NoticeStore {
    #[doc(hidden)]
    fn db(&self) -> &Connection;
    #[doc(hidden)]
    fn begin(&mut self) -> Result<Transaction<'_>, StoreError>;
    /// The condition for a notice about something that is still there.
    #[doc(hidden)]
    const IS_HERE: &str;

    /// Fills in what is known by now.
    #[doc(hidden)]
    fn complete(&self, _: &mut Notice) -> Result<(), StoreError> {
        Ok(())
    }

    /// The notices per work item, with the last thing that happened first. Without those about work
    /// that is archived or waits to be deleted.
    fn notice_groups(&self, which: Which, max: usize) -> Result<Vec<Group>, StoreError> {
        let is_here = Self::IS_HERE;
        let sql = format!(
            "WITH shown AS (SELECT * FROM notice WHERE (?1 IS NULL OR direct = ?1)
                 AND NOT (?2 AND read) AND {is_here}),
             groups AS (SELECT item, max(at) AS last FROM shown
                 GROUP BY item ORDER BY last DESC, item DESC LIMIT ?3)
             SELECT {COLUMNS} FROM shown AS notice JOIN groups ON groups.item = notice.item
             ORDER BY last DESC, notice.item DESC, at DESC, notice.id DESC"
        );
        let mut query = self.db().prepare_cached(&sql)?;
        let values = params![which.direct, which.unread_only, max as i64];
        let mut rows = query.query(values)?;
        let mut all: Vec<Group> = Vec::new();
        while let Some(row) = rows.next()? {
            let mut notice = read_notice(row)?;
            self.complete(&mut notice)?;
            if all.last().is_none_or(|it| it.item != notice.item) {
                all.push(Group {
                    item: notice.item,
                    notices: Vec::new(),
                    unread: 0,
                });
            }
            if let Some(group) = all.last_mut() {
                group.unread += usize::from(!notice.read);
                group.notices.push(notice);
            }
        }
        Ok(all)
    }

    /// Those of these that are still here, the newest first.
    fn notices(&self, ids: &[String]) -> Result<Vec<Notice>, StoreError> {
        let is_here = Self::IS_HERE;
        let sql = format!(
            "SELECT {COLUMNS} FROM notice WHERE id IN (SELECT value FROM json_each(?1))
                 AND {is_here} ORDER BY at DESC, id DESC"
        );
        let mut query = self.db().prepare_cached(&sql)?;
        let rows = query.query_map([json!(ids).to_string()], |row| Ok(read_notice(row)))?;
        let mut all = Vec::new();
        for row in rows {
            let mut notice = row??;
            self.complete(&mut notice)?;
            all.push(notice);
        }
        Ok(all)
    }

    /// How many direct ones and how many others aren't read.
    fn unread(&self) -> Result<(usize, usize), StoreError> {
        let is_here = Self::IS_HERE;
        let sql = format!(
            "SELECT ifnull(sum(direct), 0), ifnull(sum(NOT direct), 0) FROM notice
             WHERE NOT read AND {is_here}"
        );
        let mut query = self.db().prepare_cached(&sql)?;
        Ok(query.query_row([], |row| {
            Ok((
                row.get::<_, i64>(0)? as usize,
                row.get::<_, i64>(1)? as usize,
            ))
        })?)
    }

    /// For the notices about these work items: the direct ones, the others, or both.
    fn mark_read(&mut self, items: &[u64], direct: Option<bool>) -> Result<(), StoreError> {
        let sql = "UPDATE notice SET read = 1 WHERE (?2 IS NULL OR direct = ?2)
                   AND item IN (SELECT value FROM json_each(?1))";
        self.db()
            .execute(sql, params![json!(items).to_string(), direct])?;
        Ok(())
    }

    /// Marks all direct ones as read, or all others, without `except`. Gives the ids of those that
    /// weren't yet.
    fn mark_all_read(
        &mut self,
        direct: bool,
        except: &[String],
    ) -> Result<Vec<String>, StoreError> {
        let sql = "UPDATE notice SET read = 1 WHERE NOT read AND direct = ?1
                   AND id NOT IN (SELECT value FROM json_each(?2)) RETURNING id";
        let mut query = self.db().prepare_cached(sql)?;
        let ids = query.query_map(params![direct, json!(except).to_string()], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes back that these were read.
    fn mark_unread(&mut self, notices: &[String]) -> Result<(), StoreError> {
        let sql = "UPDATE notice SET read = 0 WHERE id IN (SELECT value FROM json_each(?1))";
        self.db().execute(sql, [json!(notices).to_string()])?;
        Ok(())
    }

    /// These don't come in an event any more. Call it for all of them, before showing a message for
    /// those that get one. `tag` is of that message.
    fn told(&mut self, notices: &[String], tag: Option<&str>) -> Result<(), StoreError> {
        let change = self.begin()?;
        let ids = json!(notices).to_string();
        let these = "id IN (SELECT value FROM json_each(?1))";
        let sql = format!("UPDATE notice SET told = 1 WHERE {these}");
        change.execute(&sql, [&ids])?;
        if let Some(tag) = tag {
            let sql = format!(
                "INSERT OR IGNORE INTO desktop (tag, item) SELECT ?2, item FROM notice WHERE {these}"
            );
            change.execute(&sql, [&*ids, tag])?;
        }
        Ok(change.commit()?)
    }

    /// The messages that can still be on the desktop, with the work items each is about.
    fn desktop_tags(&self) -> Result<Vec<(String, Vec<u64>)>, StoreError> {
        let sql = "SELECT tag, item FROM desktop ORDER BY tag, item";
        let mut query = self.db().prepare_cached(sql)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)))?;
        let mut all: Vec<(String, Vec<u64>)> = Vec::new();
        for row in rows {
            let (tag, item): (String, u64) = row?;
            match all.last_mut().filter(|it| it.0 == tag) {
                Some((_, items)) => items.push(item),
                None => all.push((tag, vec![item])),
            }
        }
        Ok(all)
    }

    /// Those of them that are about nothing unread any more.
    fn finished_tags(&self) -> Result<Vec<String>, StoreError> {
        let sql = format!(
            "SELECT DISTINCT tag FROM desktop WHERE tag NOT IN
                 (SELECT tag FROM desktop JOIN notice ON notice.item = desktop.item
                  WHERE direct AND NOT read AND {})",
            Self::IS_HERE
        );
        let mut query = self.db().prepare_cached(&sql)?;
        let tags = query.query_map([], |row| row.get(0))?;
        Ok(tags.collect::<rusqlite::Result<_>>()?)
    }

    /// After that message was dismissed.
    fn forget_tag(&mut self, tag: &str) -> Result<(), StoreError> {
        self.db()
            .execute("DELETE FROM desktop WHERE tag = ?1", [tag])?;
        Ok(())
    }

    /// The ids of those that nobody called [`Store::told`] for, the oldest first.
    fn untold_notices(&self) -> Result<Vec<String>, StoreError> {
        let mut query = self
            .db()
            .prepare_cached("SELECT id FROM notice WHERE NOT told ORDER BY at, id")?;
        let ids = query.query_map([], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Those that are too old, and what is more than it keeps.
    #[doc(hidden)]
    fn drop_old_notices(&mut self, now: DateTime<Utc>) -> Result<(), StoreError> {
        let sql = "DELETE FROM notice WHERE at < ?1 OR id NOT IN
                   (SELECT id FROM notice ORDER BY at DESC, id DESC LIMIT ?2)";
        let oldest = (now - KEPT_FOR).timestamp_millis();
        self.db().execute(sql, params![oldest, MOST])?;
        // Whatever comes back after that is too old to keep.
        self.db()
            .execute("DELETE FROM notice_gone WHERE at < ?1", [oldest])?;
        Ok(())
    }
}

impl NoticeStore for Store {
    /// Not archived or waiting to be deleted. With `IN`, SQLite goes through all work items, for a
    /// few notices.
    const IS_HERE: &str = "EXISTS (SELECT 1 FROM facts WHERE facts.id = notice.item)";

    fn db(&self) -> &Connection {
        &self.db
    }

    fn begin(&mut self) -> Result<Transaction<'_>, StoreError> {
        Ok(self.change()?)
    }

    /// Sync asks for the name of an agent after it told what that agent did.
    fn complete(&self, notice: &mut Notice) -> Result<(), StoreError> {
        if let (NoticeKind::Agent { .. }, Some(by)) = (&notice.kind, &mut notice.by) {
            by.name = known_agents(&self.db)?.name_of(&by.id);
        }
        Ok(())
    }
}

impl Store {
    /// What someone did in one change of a work item, such as "changed the status to Done", with
    /// the names of today.
    pub fn words_of(&self, item: u64, change: &[Entry]) -> Result<String, StoreError> {
        let sql = "SELECT 1 FROM work_item WHERE id = ?1";
        if !self.db.prepare_cached(sql)?.exists([item as i64])? {
            return Ok(String::new());
        }
        // Few changes need it, and one with many comments takes long to read.
        let whole = LazyCell::new(|| work_item_in_jira(&self.db, item).ok().flatten());
        let fields = || whole.as_ref().map(|it| &it.fields);
        let name = |field: &Logged, id: &str| name_of(&self.db, fields, field, id);
        let change: Vec<&Entry> = change.iter().collect();
        Ok(all_words(&change, &name))
    }

    /// From now on, only mentions on this work item are told.
    pub fn mute(&mut self, item: u64, on: bool) -> Result<(), StoreError> {
        let sql = match on {
            true => "INSERT OR IGNORE INTO muted (item) VALUES (?1)",
            false => "DELETE FROM muted WHERE item = ?1",
        };
        self.db.execute(sql, [item as i64])?;
        Ok(())
    }

    /// The muted work items.
    pub fn muted(&self) -> Result<Vec<u64>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT item FROM muted ORDER BY item")?;
        let all = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// What someone wants to be told.
    pub fn wishes(&self) -> Result<Wishes, StoreError> {
        Wishes::load(&self.db)
    }

    pub fn set_wishes(&mut self, wishes: &Wishes) -> Result<(), StoreError> {
        let json = serde_json::to_string(wishes).map_err(|_| StoreError::Damaged)?;
        self.set_setting(WISHES, &json)
    }

    /// Stores these as if sync worked them out, for a made-up site.
    #[doc(hidden)]
    pub fn add_notices(&mut self, all: &[Notice]) -> Result<(), StoreError> {
        let change = self.change()?;
        for notice in all {
            let item = work_item_in_jira(&change, notice.item)?;
            let space = item.as_ref().and_then(space_of);
            keep(&change, space, std::slice::from_ref(notice))?;
        }
        Ok(change.commit()?)
    }

    /// The work items that wait for history before their notices are made.
    pub(crate) fn notices_waiting(&self) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT item FROM notice_state JOIN work_item ON id = item
                   WHERE notice_state.updated IS NOT work_item.updated";
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }
}
