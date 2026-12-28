//! The fields that JQL and cards need, per work item, and all of them together in memory.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    adf,
    agents::{self, Session},
    board::{Cover, StatusChange, time_in_column::History},
    details::name_of,
    development::{self, Development},
    goals::HomeKind,
    model::{RefKind, Reference, WorkItem},
    store::{Store, StoreError},
};

/// Longer texts are only for reading, and Jira finds them in its own way.
const LONGEST_TEXT: usize = 255;
/// With more work items than this, reading everything at once can be faster than one by one.
const MANY: usize = 100;
/// It is when they are more than one in this many.
const SHARE: usize = 20;
/// How many letters of those a card can show.
const START: usize = 500;

/// Fields that JQL can't answer from here, or that are lists of their own.
pub(crate) const LEFT_OUT: [&str; 10] = [
    "aggregateprogress",
    "comment",
    "issuelinks",
    "lastViewed",
    "progress",
    "subtasks",
    "timetracking",
    "votes",
    "watches",
    "worklog",
];

/// Something with an id: a status, person, sprint or option. A label has its text in both.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Named {
    #[serde(rename = "i")]
    pub id: Arc<str>,
    #[serde(rename = "n")]
    pub name: Arc<str>,
}

/// The value of one field. Changing what is kept here needs a new layout of the store.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Fact {
    #[serde(rename = "s")]
    Text(Arc<str>),
    /// The start of a longer text, for on a card. Empty for a value that we don't keep.
    #[serde(rename = "l")]
    Long(Arc<str>),
    #[serde(rename = "n")]
    Number(f64),
    #[serde(rename = "t")]
    Time(DateTime<Utc>),
    #[serde(rename = "d")]
    Date(NaiveDate),
    /// Shared, because most work items have the same few statuses, people and options.
    #[serde(rename = "i")]
    Items(Arc<[Named]>),
    #[serde(rename = "v")]
    Development(Development),
    #[serde(rename = "a")]
    Agents(Arc<[Session]>),
}

/// Without what is in it, so Jira content can't end up in a log.
impl fmt::Debug for Fact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Fact::Text(_) => "Text",
            Fact::Long(_) => "Long",
            Fact::Number(_) => "Number",
            Fact::Time(_) => "Time",
            Fact::Date(_) => "Date",
            Fact::Items(_) => "Items",
            Fact::Development(_) => "Development",
            Fact::Agents(_) => "Agents",
        })
    }
}

impl Fact {
    /// Goes by the shape of the value, not by the type of the field. `None` when it is empty.
    fn of(field: &str, value: &Value) -> Option<Fact> {
        let unknown = || Fact::Long("".into());
        Some(match value {
            Value::Null => return None,
            Value::Bool(_) => unknown(),
            Value::Number(number) => number.as_f64().map_or_else(unknown, Fact::Number),
            Value::String(text) if text.is_empty() => return None,
            Value::String(text) if field == "summary" => Fact::Text((&**text).into()),
            Value::String(text) => {
                if let Some(date) = date(text) {
                    Fact::Date(date)
                } else if let Some(time) = time(text) {
                    Fact::Time(time)
                } else if let Some(development) = development::read(value) {
                    Fact::Development(development)
                } else if text.len() > LONGEST_TEXT {
                    Fact::Long(start(text))
                } else {
                    Fact::Text((&**text).into())
                }
            }
            Value::Array(list) if list.is_empty() => return None,
            Value::Array(list) if agents::is_field(list) => {
                Fact::Agents(agents::read(value)?.into())
            }
            Value::Array(list) => {
                let items: Option<_> = list.iter().map(|value| Named::of(field, value)).collect();
                items.map_or_else(unknown, Fact::Items)
            }
            Value::Object(_) if value["type"] == "doc" => Fact::Long(start(&adf::plain(value))),
            Value::Object(_) => {
                Named::of(field, value).map_or_else(unknown, |one| Fact::Items([one].into()))
            }
        })
    }
}

fn start(text: &str) -> Arc<str> {
    let end = text.char_indices().nth(START);
    text[..end.map_or(text.len(), |(at, _)| at)].into()
}

impl Named {
    fn of(field: &str, value: &Value) -> Option<Named> {
        if let Some(text) = value.as_str() {
            let text: Arc<str> = text.into();
            return Some(Named {
                id: text.clone(),
                name: text,
            });
        }
        let first = |names: &[&str]| -> Option<Arc<str>> {
            names.iter().find_map(|name| match &value[*name] {
                Value::String(text) => Some((&**text).into()),
                Value::Number(number) => Some(number.to_string().into()),
                _ => None,
            })
        };
        Some(Named {
            id: first(&["id", "accountId", "key", "groupId"])?,
            name: match field {
                "parent" => value["key"].as_str()?.into(),
                _ if value["child"].is_object() => name_of(value)?.into(),
                _ => match first(&["name", "displayName", "value"]) {
                    Some(name) => name,
                    // Jira has only the id of a goal, and its name comes later.
                    None => HomeKind::of(value["id"].as_str()?)?.unknown().into(),
                },
            },
        })
    }
}

pub(crate) fn date(text: &str) -> Option<NaiveDate> {
    // Without the length, a single digit for the month would be a date too.
    let date = (text.len() == 10).then(|| NaiveDate::parse_from_str(text, "%Y-%m-%d"));
    date?.ok()
}

/// A time as Jira writes it.
pub fn time(text: &str) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z"));
    Some(time.ok()?.to_utc())
}

/// A link to another work item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    #[serde(rename = "i")]
    pub id: Arc<str>,
    /// The id of its type, such as the one that Jira calls "Blocks".
    #[serde(rename = "k")]
    pub kind: Arc<str>,
    /// It may not be in the local copy.
    #[serde(rename = "o")]
    pub other: u64,
    /// This one "blocks" the other, and not the other way around.
    #[serde(rename = "w")]
    pub outward: bool,
}

impl Link {
    fn of(link: &Value) -> Option<Link> {
        let outward = link["outwardIssue"].is_object();
        let other = if outward {
            "outwardIssue"
        } else {
            "inwardIssue"
        };
        Some(Link {
            id: link["id"].as_str()?.into(),
            kind: link["type"]["id"].as_str()?.into(),
            other: link[other]["id"].as_str()?.parse().ok()?,
            outward,
        })
    }
}

/// What JQL and cards need to know about one work item.
#[derive(Clone, PartialEq)]
pub struct Facts {
    pub id: u64,
    pub key: Arc<str>,
    /// The ids of its fields, sorted. Work items with the same fields share this list, so looking
    /// a field up only reads memory of this work item for the value itself.
    names: Arc<[Arc<str>]>,
    /// What is in each of them, in the same order.
    values: Box<[Fact]>,
    pub(crate) links: Box<[Link]>,
}

impl fmt::Debug for Facts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Facts({})", self.key)
    }
}

impl Facts {
    pub fn of(item: &WorkItem) -> Facts {
        let fields = item.fields.as_object().into_iter().flatten();
        let mut fields: Vec<(Arc<str>, Fact)> = fields
            .filter(|(field, _)| !LEFT_OUT.contains(&field.as_str()))
            .filter_map(|(field, value)| Some((field.as_str().into(), Fact::of(field, value)?)))
            .collect();
        fields.sort_by(|(a, _), (b, _)| a.cmp(b));
        let links = item.fields["issuelinks"].as_array().into_iter().flatten();
        let links = links.filter_map(Link::of).collect();
        Facts::new(item.id, item.key.as_str().into(), fields, links)
    }

    /// `fields` are sorted by their id.
    pub(crate) fn new(
        id: u64,
        key: Arc<str>,
        fields: Vec<(Arc<str>, Fact)>,
        links: Box<[Link]>,
    ) -> Facts {
        let (names, values): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
        Facts {
            id,
            key,
            names: names.into(),
            values: values.into(),
            links,
        }
    }

    pub(crate) fn set(&mut self, field: &str, fact: Fact) {
        let mut values = std::mem::take(&mut self.values).into_vec();
        match self.names.binary_search_by(|id| (**id).cmp(field)) {
            Ok(at) => values[at] = fact,
            Err(at) => {
                values.insert(at, fact);
                let mut names = self.names.to_vec();
                names.insert(at, field.into());
                self.names = names.into();
            }
        }
        self.values = values.into();
    }

    /// A copy in which these fields are empty.
    pub(crate) fn without(&self, fields: &[&str]) -> Facts {
        let kept = self.fields().filter(|(id, _)| !fields.contains(&&***id));
        let kept = kept.map(|(id, fact)| (id.clone(), fact.clone()));
        let (key, links) = (self.key.clone(), self.links.clone());
        Facts::new(self.id, key, kept.collect(), links)
    }

    /// Every field that has a value, by its id, sorted.
    pub(crate) fn fields(&self) -> impl Iterator<Item = (&Arc<str>, &Fact)> {
        self.names.iter().zip(&self.values)
    }

    /// Its linked work items, in both directions.
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The value of a field, by its id, such as `customfield_10019`. `None` when it is empty.
    pub fn get(&self, field: &str) -> Option<&Fact> {
        let found = self.names.binary_search_by(|id| (**id).cmp(field));
        found.ok().map(|at| &self.values[at])
    }

    /// Whether one of the values of a field has this id.
    pub fn has(&self, field: &str, id: &str) -> bool {
        matches!(self.get(field), Some(Fact::Items(all)) if all.iter().any(|it| *it.id == *id))
    }

    /// The only or first item of a field such as status, issuetype, priority, assignee or parent.
    pub fn first(&self, field: &str) -> Option<&Named> {
        match self.get(field)? {
            Fact::Items(items) => items.first(),
            _ => None,
        }
    }

    /// Goes over the fields once, which is a lot faster than looking up each of them.
    pub(crate) fn basics(&self) -> Basics<'_> {
        let mut basics = Basics::default();
        for (field, fact) in self.fields() {
            // Doesn't look at the value of any other field, because that takes most of the time.
            match &**field {
                "assignee" => basics.assignee = items(fact).first(),
                "issuetype" => basics.issuetype = items(fact).first(),
                "labels" => basics.labels = items(fact),
                "parent" => basics.parent = items(fact).first(),
                "priority" => basics.priority = items(fact).first(),
                "project" => basics.project = items(fact).first(),
                "status" => basics.status = items(fact).first(),
                "updated" => {
                    if let Fact::Time(time) = fact {
                        basics.updated = Some(*time);
                    }
                }
                _ => {}
            }
        }
        basics
    }

    /// Several fields at once, by [`Index::shared`]. Comparing addresses instead of texts makes
    /// this a lot faster than [`Facts::get`] for each of them.
    pub(crate) fn look_up<const N: usize>(
        &self,
        wanted: &[Option<&Arc<str>>; N],
    ) -> [Option<&Fact>; N] {
        let mut found = [None; N];
        for (field, fact) in self.fields() {
            for (wanted, found) in wanted.iter().zip(&mut found) {
                if wanted.is_some_and(|wanted| Arc::ptr_eq(wanted, field)) {
                    *found = Some(fact);
                }
            }
        }
        found
    }

    pub(crate) fn parent(&self) -> Option<u64> {
        self.first("parent")?.id.parse().ok()
    }

    /// All items of a field such as labels or sprints.
    pub fn items(&self, field: &str) -> &[Named] {
        self.get(field).map_or(&[], items)
    }

    /// Everything with an id, with the field it is in.
    pub fn named(&self) -> impl Iterator<Item = (&Arc<str>, &Named)> {
        self.fields().flat_map(|(field, fact)| {
            let items = items(fact).iter();
            items.map(move |item| (field, item))
        })
    }
}

fn items(fact: &Fact) -> &[Named] {
    match fact {
        Fact::Items(items) => items,
        _ => &[],
    }
}

/// The fields that every card needs.
#[derive(Default)]
pub(crate) struct Basics<'a> {
    pub assignee: Option<&'a Named>,
    pub issuetype: Option<&'a Named>,
    pub labels: &'a [Named],
    pub parent: Option<&'a Named>,
    pub priority: Option<&'a Named>,
    pub project: Option<&'a Named>,
    pub status: Option<&'a Named>,
    pub updated: Option<DateTime<Utc>>,
}

/// The sprints, versions and components in a work item, as Jira had them when it gave the item.
pub(crate) fn references_in(item: &WorkItem) -> Vec<Reference> {
    let space: Option<u64> = item.fields["project"]["id"]
        .as_str()
        .and_then(|id| id.parse().ok());
    let mut found = Vec::new();
    for (field, value) in item.fields.as_object().into_iter().flatten() {
        let values = match value {
            Value::Array(list) => list.as_slice(),
            one => std::slice::from_ref(one),
        };
        for value in values {
            let kind = if value["boardId"].is_number() && value["state"].is_string() {
                RefKind::Sprint
            } else if value["released"].is_boolean() {
                RefKind::Version
            } else if field == "components" {
                RefKind::Component
            } else {
                continue;
            };
            let Some(Named { id, name }) = Named::of(field, value) else {
                continue;
            };
            let mut json = value.clone();
            if kind != RefKind::Sprint {
                // The lists of a space have this, and work items don't.
                let Some(space) = space else { continue };
                json["projectId"] = space.into();
            }
            found.push(Reference {
                kind,
                id: id.to_string(),
                name: name.to_string(),
                json,
            });
        }
    }
    found
}

/// The facts of every work item in the local copy, in memory, and what else its card needs.
#[derive(Clone, Default)]
pub struct Index {
    items: HashMap<u64, Arc<Facts>>,
    keys: HashMap<Arc<str>, u64>,
    /// By parent, lowest id first.
    children: HashMap<u64, Vec<u64>>,
    /// Per field, how many times something is used.
    uses: HashMap<Arc<str>, HashMap<Named, u32>>,
    /// The ones whose history is here. An empty list means that the status never changed.
    changes: HashMap<u64, Arc<[StatusChange]>>,
    covers: HashMap<u64, Cover>,
    /// One copy of every id and name.
    // ponytail: texts nobody uses any more stay until the next start.
    texts: Texts,
    /// The same for lists of fields, and for what is in a field.
    names: HashSet<Arc<[Arc<str>]>>,
    lists: HashSet<Arc<[Named]>>,
}

impl Index {
    pub fn load(store: &Store) -> Result<Index, StoreError> {
        let mut index = Index::default();
        store.each_facts(|facts| index.put(facts))?;
        index.load_extras(store)?;
        Ok(index)
    }

    /// Reads these work items again, and their sub-tasks, which are in the sprint of their parent.
    /// Forgets the ones that are gone.
    pub fn reload(&mut self, store: &Store, keys: &[String]) -> Result<(), StoreError> {
        let mut keys = keys.to_vec();
        for at in 0..keys.len() {
            keys.extend(store.subtask_keys(&keys[at])?);
        }
        keys.sort_unstable();
        keys.dedup();
        let many = keys.len() > MANY && keys.len() * SHARE > self.items.len();
        for key in &keys {
            match store.facts(key)? {
                Some(facts) => {
                    let id = facts.id;
                    self.put(facts);
                    if !many {
                        if let Some(history) = store.status_history(id)? {
                            self.keep(id, history);
                        }
                        self.covers
                            .extend(store.cover(id)?.map(|cover| (id, cover)));
                    }
                }
                None => {
                    if let Some(&id) = self.keys.get(&**key) {
                        self.forget(id);
                    }
                }
            }
        }
        match many {
            true => self.load_extras(store),
            false => Ok(()),
        }
    }

    /// Reads the status changes and covers of all work items.
    fn load_extras(&mut self, store: &Store) -> Result<(), StoreError> {
        self.changes.clear();
        for (id, history) in store.all_status_histories()? {
            self.keep(id, history);
        }
        self.covers = store.covers()?;
        Ok(())
    }

    /// Only when they are up to date, because a card without days is better than a wrong number.
    fn keep(&mut self, id: u64, history: History) {
        let status = self.item(id).and_then(|item| item.first("status"));
        if status.map(|status| &*status.id) == history.status.as_deref() {
            self.changes.insert(id, history.changes.into());
        }
    }

    /// A copy in which these work items look different. It shares the facts of the others.
    pub(crate) fn with(&self, changed: impl Iterator<Item = Facts>) -> Index {
        let mut index = self.clone();
        for facts in changed {
            let id = facts.id;
            let status = |facts: &Facts| facts.first("status").map(|it| it.id.clone());
            let is_same = self
                .item(id)
                .is_some_and(|old| status(old) == status(&facts));
            index.put(facts);
            if let Some(changes) = self.changes.get(&id).filter(|_| is_same) {
                index.changes.insert(id, changes.clone());
            }
            if let Some(cover) = self.covers.get(&id) {
                index.covers.insert(id, cover.clone());
            }
        }
        index
    }

    pub fn item(&self, id: u64) -> Option<&Facts> {
        self.items.get(&id).map(|item| &**item)
    }

    pub fn by_key(&self, key: &str) -> Option<&Facts> {
        self.item(*self.keys.get(key)?)
    }

    /// The one copy of the id of a field that all facts here use, for [`Facts::look_up`]. `None`
    /// when no work item has it.
    pub(crate) fn shared(&self, field: &str) -> Option<&Arc<str>> {
        self.texts.0.get(field)
    }

    /// The oldest first, with the moves that Jira doesn't have yet. `None` while they
    /// aren't here, or are from before its last move.
    pub fn status_changes(&self, id: u64) -> Option<&[StatusChange]> {
        self.changes.get(&id).map(|changes| &**changes)
    }

    pub fn cover(&self, id: u64) -> Option<&Cover> {
        self.covers.get(&id)
    }

    pub fn children(&self, id: u64) -> &[u64] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Facts> {
        self.items.values().map(|item| &**item)
    }

    /// Everything that some work item has in this field, such as all its sprints. Something that
    /// was renamed comes once per name, because old work items keep the old one.
    pub fn named_in(&self, field: &str) -> impl Iterator<Item = &Named> {
        self.uses.get(field).into_iter().flat_map(HashMap::keys)
    }

    /// How many work items have this one in this field, whatever it was called then.
    pub fn count_in(&self, field: &str, id: &str) -> usize {
        let uses = self.uses.get(field).into_iter().flatten();
        let uses = uses.filter(|(named, _)| *named.id == *id);
        uses.map(|(_, count)| *count as usize).sum()
    }

    /// The ids of [`Index::named_in`].
    pub fn ids_in(&self, field: &str) -> impl Iterator<Item = &Arc<str>> {
        self.named_in(field).map(|named| &named.id)
    }

    fn put(&mut self, mut facts: Facts) {
        self.forget(facts.id);
        // Another work item had this key before.
        if let Some(&id) = self.keys.get(&facts.key) {
            self.forget(id);
        }
        facts.names = match self.names.get(&facts.names) {
            Some(known) => known.clone(),
            None => {
                let names = facts.names.iter().map(|name| self.texts.share(name));
                let names: Arc<[_]> = names.collect();
                self.names.insert(names.clone());
                names
            }
        };
        for fact in &mut facts.values {
            if let Fact::Items(items) = fact {
                *items = match self.lists.get(items) {
                    Some(known) => known.clone(),
                    None => {
                        let items = items.iter().map(|item| Named {
                            id: self.texts.share(&item.id),
                            name: self.texts.share(&item.name),
                        });
                        let items: Arc<[_]> = items.collect();
                        self.lists.insert(items.clone());
                        items
                    }
                };
            }
        }
        for link in &mut facts.links {
            link.kind = self.texts.share(&link.kind);
        }
        for (field, named) in facts.named() {
            let uses = self.uses.entry(field.clone()).or_default();
            *uses.entry(named.clone()).or_default() += 1;
        }
        if let Some(parent) = facts.parent() {
            let children = self.children.entry(parent).or_default();
            let at = children.partition_point(|child| *child < facts.id);
            children.insert(at, facts.id);
        }
        self.keys.insert(facts.key.clone(), facts.id);
        self.items.insert(facts.id, Arc::new(facts));
    }

    fn forget(&mut self, id: u64) {
        let Some(facts) = self.items.remove(&id) else {
            return;
        };
        self.keys.remove(&facts.key);
        self.changes.remove(&id);
        self.covers.remove(&id);
        if let Some(parent) = facts.parent()
            && let Some(children) = self.children.get_mut(&parent)
        {
            children.retain(|child| *child != id);
        }
        for (field, named) in facts.named() {
            if let Some(uses) = self.uses.get_mut(field)
                && let Some(count) = uses.get_mut(named)
            {
                *count -= 1;
                if *count == 0 {
                    uses.remove(named);
                }
            }
        }
    }
}

/// Makes equal texts use the same memory.
#[derive(Clone, Default)]
struct Texts(HashSet<Arc<str>>);

impl Texts {
    fn share(&mut self, text: &Arc<str>) -> Arc<str> {
        if let Some(known) = self.0.get(text) {
            return known.clone();
        }
        self.0.insert(text.clone());
        text.clone()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::{rows::tests::best_of_ten, store::DbKey};

    fn item(id: u64, key: &str, fields: Value) -> WorkItem {
        WorkItem {
            id,
            key: key.into(),
            space_key: "AB".into(),
            updated: DateTime::from_timestamp(id as i64, 0).unwrap(),
            fields,
        }
    }

    fn fact(field: &str, value: Value) -> Option<Fact> {
        let facts = Facts::of(&item(1, "AB-1", json!({ field: value })));
        facts.get(field).cloned()
    }

    fn items(all: &[(&str, &str)]) -> Option<Fact> {
        let named = |(id, name): &(&str, &str)| Named {
            id: (*id).into(),
            name: (*name).into(),
        };
        Some(Fact::Items(all.iter().map(named).collect()))
    }

    fn new_store() -> (TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        (dir, store)
    }

    // Compared with `==`, because the debug output says only which kind it is.
    #[test]
    fn facts_by_shape() {
        let text = |text: &str| Some(Fact::Text(text.into()));
        let long = |text: &str| Some(Fact::Long(text.into()));
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert!(fact("duedate", json!("2026-12-24")) == Some(Fact::Date(date)));
        let time = "2026-12-24T19:59:18.731Z".parse().unwrap();
        assert!(fact("created", json!("2026-12-24T20:59:18.731+0100")) == Some(Fact::Time(time)));
        assert!(fact("points", json!(5.5)) == Some(Fact::Number(5.5)));
        assert!(fact("colour", json!("dark_orange")) == text("dark_orange"));
        assert!(fact("almost", json!("2026-1-5")) == text("2026-1-5"));

        let user = json!({"self": "x", "accountId": "70121:kim", "displayName": "Kim"});
        assert!(fact("assignee", user) == items(&[("70121:kim", "Kim")]));
        let option = json!({"self": "x", "id": "10016", "value": "To Do"});
        assert!(fact("option", option) == items(&[("10016", "To Do")]));
        let sprint = json!([{"id": 7, "name": "Sprint 7", "state": "active", "boardId": 3}]);
        assert!(fact("sprint", sprint) == items(&[("7", "Sprint 7")]));
        let parent = json!({"id": "9", "key": "AB-9", "fields": {"summary": "Parent"}});
        assert!(fact("parent", parent) == items(&[("9", "AB-9")]));
        assert!(fact("labels", json!(["a", "b"])) == items(&[("a", "a"), ("b", "b")]));

        assert!(fact("description", json!({"type": "doc", "content": []})) == long(""));
        assert!(fact("notes", json!("x".repeat(256))) == long(&"x".repeat(256)));
        assert!(fact("notes", json!("é".repeat(900))) == long(&"é".repeat(500)));
        let words = adf::from_markdown("Some **bold** words");
        assert!(fact("notes", words) == long("Some bold words"));
        assert!(fact("notes", json!("x".repeat(255))) == text(&"x".repeat(255)));
        assert!(fact("mixed", json!([{"id": "1", "name": "One"}, 5])) == long(""));

        let japanese = "顧".repeat(90);
        for summary in ["2026-12-24", &japanese] {
            assert!(fact("summary", json!(summary)) == text(summary));
        }
    }

    #[test]
    fn empty_is_absent() {
        for empty in [json!(null), json!([]), json!("")] {
            assert!(fact("labels", empty.clone()).is_none(), "{empty}");
        }
    }

    #[test]
    fn comments_stay_out() {
        let comments: Vec<_> = (0..200).map(|id| json!({"id": id, "name": "x"})).collect();
        let one = json!([{"id": "1", "name": "x"}]);
        let facts = Facts::of(&item(
            1,
            "AB-1",
            json!({
                "comment": {"comments": comments, "total": 200}, "worklog": {"worklogs": []},
                "subtasks": one, "issuelinks": one, "summary": "Kept",
            }),
        ));
        let fields: Vec<&str> = facts.fields().map(|(field, _)| &**field).collect();
        assert_eq!(fields, ["summary"]);
    }

    #[test]
    fn links_in_the_facts() {
        let (_dir, mut store) = new_store();
        let kind = json!({"id": "10007", "name": "Blokkeert"});
        let links = json!([
            {"id": "1", "type": kind, "outwardIssue": {"id": "2", "key": "AB-2"}},
            {"id": "4", "type": kind, "inwardIssue": {"id": "99", "key": "CD-9"}},
            {"id": "5", "type": kind},
        ]);
        let linked = item(1, "AB-1", json!({ "issuelinks": links }));
        store
            .save_work_items(&[linked, item(2, "AB-2", json!({}))])
            .unwrap();
        let index = Index::load(&store).unwrap();
        let link = |id: &str, other, outward| Link {
            id: id.into(),
            kind: "10007".into(),
            other,
            outward,
        };
        // The other one of the second isn't copied.
        assert_eq!(
            index.item(1).unwrap().links(),
            [link("1", 2, true), link("4", 99, false)]
        );
        assert!(index.item(2).unwrap().links().is_empty());
    }

    #[test]
    fn jira_content_never_in_debug() {
        let facts = Facts::of(&item(1, "AB-1", json!({"summary": "Secret"})));
        assert_eq!(
            format!("{facts:?} {:?}", facts.get("summary")),
            "Facts(AB-1) Some(Text)"
        );
    }

    #[test]
    fn index_equals_the_facts() {
        let (_dir, mut store) = new_store();
        let all = [
            item(
                1,
                "AB-1",
                json!({"labels": ["a"], "points": 0.1, "duedate": "2026-12-24"}),
            ),
            item(
                2,
                "AB-2",
                json!({"created": "2026-12-24T20:59:18.731+0100", "x": {"y": 1}}),
            ),
        ];
        store.save_work_items(&all).unwrap();
        let index = Index::load(&store).unwrap();
        assert_eq!(index.iter().count(), 2);
        for item in &all {
            assert!(index.item(item.id) == Some(&Facts::of(item)));
            assert!(index.by_key(&item.key) == Some(&Facts::of(item)));
        }
    }

    #[test]
    fn reload_moves_and_forgets() {
        let (_dir, mut store) = new_store();
        let child = |id: u64, key: &str, sprint: u64| {
            let sprint = json!([{"id": sprint, "name": "Sprint"}]);
            item(
                id,
                key,
                json!({"parent": {"id": "1", "key": "AB-1"}, "sprint": sprint}),
            )
        };
        store
            .save_work_items(&[
                item(1, "AB-1", json!({})),
                child(3, "AB-3", 7),
                child(2, "AB-2", 7),
            ])
            .unwrap();
        let mut index = Index::load(&store).unwrap();
        assert_eq!(index.children(1), [2, 3]);
        let sprints = |index: &Index| -> Vec<String> {
            let mut ids: Vec<_> = index.ids_in("sprint").map(|id| id.to_string()).collect();
            ids.sort();
            ids
        };
        assert_eq!(sprints(&index), ["7"]);

        // 2 moves to another space and sprint.
        store.save_work_items(&[child(2, "CD-1", 8)]).unwrap();
        index.reload(&store, &["CD-1".into()]).unwrap();
        assert!(index.by_key("AB-2").is_none());
        assert_eq!(index.by_key("CD-1").unwrap().id, 2);
        assert_eq!(index.children(1), [2, 3]);
        assert_eq!(sprints(&index), ["7", "8"]);

        let gone = store.remove_work_items(&[3]).unwrap();
        index.reload(&store, &gone).unwrap();
        assert!(index.item(3).is_none() && index.by_key("AB-3").is_none());
        assert_eq!(index.children(1), [2]);
        assert_eq!(sprints(&index), ["8"]);

        // Another work item takes over a key.
        store
            .save_work_items(&[item(9, "CD-1", json!({}))])
            .unwrap();
        index.reload(&store, &["CD-1".into()]).unwrap();
        assert_eq!(index.by_key("CD-1").unwrap().id, 9);
        assert!(index.item(2).is_none());
        assert_eq!(index.children(1), Vec::<u64>::new());
    }

    /// Run with `--release -- --ignored`.
    #[test]
    #[ignore = "measures time, so it needs a release build"]
    fn ten_thousand_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
        let mut store = Store::open(&path, &key).unwrap();
        let all = (1..=10_000).map(|id| {
            let person = id % 12;
            let person = json!({"accountId": format!("70121:{person}"), "displayName": "Kim"});
            let mut fields = json!({
                "summary": format!("Made-up work item {id}"), "assignee": person,
                "reporter": person, "creator": person, "labels": ["one", "two"],
                "project": {"id": "1", "key": "AB", "name": "Space"},
                "status": {"id": (id % 6).to_string(), "name": "To Do"},
                "issuetype": {"id": "1", "name": "Bug"}, "priority": {"id": "3", "name": "High"},
                "created": "2026-12-24T20:59:18.731+0100", "duedate": "2026-12-24",
                "updated": "2026-12-24T20:59:18.731+0100",
                "description": {"type": "doc", "content": ["Made-up text. ".repeat(100)]},
            });
            for custom in 0..15 {
                let value = json!({"id": "10016", "value": "To Do"});
                fields[format!("customfield_{custom}")] = value;
            }
            item(id, &format!("AB-{id}"), fields)
        });
        store.save_work_items(&all.collect::<Vec<_>>()).unwrap();
        drop(store);
        // As at the start of the app, so with a new connection.
        let time = best_of_ten(|| {
            let store = Store::open(&path, &key).unwrap();
            assert_eq!(Index::load(&store).unwrap().iter().count(), 10_000);
        });
        println!("read in {time:?}");
        assert!(time.as_millis() < 300, "{time:?}");
    }
}
