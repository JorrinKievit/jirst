//! What the fields of work items were at any moment.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{Entry, FIX_VERSIONS, Fields, Logged, SPENT, side_by_side};
use crate::{
    edits::{
        Change, Edit, all_edits,
        fields::{ORIGINAL, REMAINING},
        is_new,
    },
    facts::{Fact, Facts, Index},
    model::RefKind,
    store::{Store, StoreError},
};

/// What the fields of these work items were at any moment.
pub struct Past {
    items: HashMap<u64, One>,
    /// Fields that this site doesn't have, so nobody can miss their history.
    absent: Vec<Logged>,
}

struct One {
    created: DateTime<Utc>,
    /// The version of Jira that is here.
    updated: DateTime<Utc>,
    /// The oldest first, with the edits that wait. It ends with the values of now.
    entries: Vec<Entry>,
    /// The values of now that never changed.
    now: Vec<(Logged, Now)>,
    /// The fields whose history is here. `None` for all, which goes for a work item that Jira
    /// doesn't have.
    known: Option<Arc<[Logged]>>,
    /// Has entries of these fields, although an update made them old.
    old: Vec<Logged>,
    is_fresh: bool,
    /// Jira gave its history once, which can be old by now.
    has_log: bool,
    /// The parent of a sub-task, which is in the sprints of that parent.
    // ponytail: a sub-task that went to another parent gets all sprints of the new one. The
    // log of both parents says when, if a report ever needs it.
    above: Option<u64>,
}

/// An id that a work item has now, with when it came if we know, and otherwise the last moment that
/// it can have.
type Came = (Arc<str>, Option<DateTime<Utc>>, DateTime<Utc>);

enum Now {
    /// With when each came, if that isn't when the work item was created.
    Ids(Vec<(Arc<str>, Option<DateTime<Utc>>)>),
    Number(f64),
}

impl Past {
    /// Leaves out work items that aren't in the local copy.
    pub fn load(store: &Store, index: &Index, items: &[u64]) -> Result<Past, StoreError> {
        let fields = Fields::load(store)?;
        let absent = [Logged::Sprint, Logged::Flag].into_iter();
        let absent = absent.filter(|it| fields.id(it).is_none()).collect();
        if items.is_empty() {
            let items = HashMap::new();
            return Ok(Past { items, absent });
        }
        let work_types = store.references(RefKind::WorkType)?;
        let subtasks: HashSet<&str> = work_types
            .iter()
            .filter(|it| it.json["subtask"] == true)
            .map(|it| &*it.id)
            .collect();
        let above = |item: &Facts| {
            let kind = item.first("issuetype")?;
            subtasks.contains(&*kind.id).then(|| item.parent())?
        };
        let mut ids: Vec<u64> = items.to_vec();
        let parents = items.iter().filter_map(|id| above(index.item(*id)?));
        ids.extend(parents);
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|id| index.item(*id).is_some());

        let mut edits: HashMap<u64, Vec<Edit>> = HashMap::new();
        for edit in all_edits(&store.db)? {
            if !edit.is_refused() {
                edits.entry(edit.item).or_default().push(edit);
            }
        }
        let states = store.log_states(&ids)?;
        // Nearly all have the same fields.
        let mut sets: HashMap<&str, Arc<[Logged]>> = HashMap::new();
        for state in states.values().filter(|state| state.log.is_some()) {
            if !sets.contains_key(&*state.fields) {
                let asked: Vec<String> =
                    serde_json::from_str(&state.fields).map_err(|_| StoreError::Damaged)?;
                let known = asked.iter().map(|field| fields.logged(field)).collect();
                sets.insert(&state.fields, known);
            }
        }
        let logs = store.history_of(&ids)?;
        let all = side_by_side(logs, |(id, entries)| {
            // It can have gone since the index was read.
            let (Some(facts), Some(state)) = (index.item(id), states.get(&id)) else {
                return Ok(None);
            };
            let updated = state.updated;
            let is_fresh = is_new(id)
                || state
                    .log
                    .is_some_and(|log| log >= updated.timestamp_millis());
            // An old log can't tell that a field never changed, only what its entries say.
            let known = match is_fresh {
                _ if is_new(id) => None,
                false => Some(Arc::default()),
                true => sets.get(&*state.fields).cloned(),
            };
            let mut old: Vec<Logged> = Vec::new();
            for entry in &entries {
                let is_known = known.as_ref().is_none_or(|all| all.contains(&entry.field));
                if !is_known && !old.contains(&entry.field) {
                    old.push(entry.field.clone());
                }
            }
            let created = match facts.get("created") {
                Some(Fact::Time(created)) => *created,
                _ => updated,
            };
            let mut one = One {
                created,
                updated,
                entries,
                now: Vec::new(),
                known,
                old,
                is_fresh,
                has_log: state.log.is_some(),
                above: above(facts),
            };
            for edit in edits.get(&id).into_iter().flatten() {
                one.add_edit(edit, &fields, facts);
            }
            one.add_now(facts, &fields, index);
            Ok(Some((id, one)))
        })?;
        Ok(Past {
            items: all.into_iter().flatten().collect(),
            absent,
        })
    }

    /// The id of its status. `None` before it was created, and for a time that isn't known.
    pub fn status(&self, item: u64, at: DateTime<Utc>) -> Option<&str> {
        let one = self.items.get(&item)?.at(&Logged::Status, at)?;
        match one.value(&Logged::Status, at) {
            Ok(entry) => entry,
            Err(Some(Now::Ids(ids))) => ids.first().map(|(id, _)| &**id),
            Err(_) => None,
        }
    }

    /// An estimate, or a time in seconds. `None` when it is empty, and as in [`Past::status`].
    pub fn number(&self, item: u64, field: &Logged, at: DateTime<Utc>) -> Option<f64> {
        let one = self.items.get(&item)?.at(field, at)?;
        match one.value(field, at) {
            Ok(entry) => entry?.parse().ok(),
            Err(Some(Now::Number(number))) => Some(*number),
            Err(_) => None,
        }
    }

    /// Whether it was in a sprint or version, or had a component or child. A sub-task is in the
    /// sprints of its parent.
    pub fn has(&self, item: u64, field: &Logged, id: &str, at: DateTime<Utc>) -> bool {
        let Some(mut one) = self.items.get(&item) else {
            return false;
        };
        if at < one.created {
            return false;
        }
        if *field == Logged::Sprint
            && let Some(above) = one.above.and_then(|above| self.items.get(&above))
        {
            one = above;
        }
        let Some(one) = one.at(field, at) else {
            return false;
        };
        let now = |now: Option<&Now>| match now {
            Some(Now::Ids(ids)) => ids
                .iter()
                .any(|(own, since)| **own == *id && since.is_none_or(|since| since <= at)),
            _ => false,
        };
        if *field == Logged::Sprint {
            return match one.value(field, at) {
                Ok(entry) => ids_in(entry).any(|own| own == id),
                Err(value) => now(value),
            };
        }
        // The others have an entry per id that came or went.
        let is = |value: &Option<String>| value.as_deref() == Some(id);
        let mut own = one
            .entries
            .iter()
            .filter(|it| it.field == *field && (is(&it.from) || is(&it.to)))
            .peekable();
        let Some(first) = own.peek() else {
            return now(one.now(field));
        };
        let before = is(&first.from);
        own.take_while(|it| it.at <= at)
            .last()
            .map_or(before, |it| is(&it.to))
    }

    /// Everything that changed, the oldest first, with the edits that wait.
    pub fn changes(&self, item: u64) -> impl Iterator<Item = &Entry> {
        self.items.get(&item).into_iter().flat_map(|it| &it.entries)
    }

    /// Whether it is known what this field was before the last update.
    pub(crate) fn knows(&self, item: u64, field: &Logged) -> bool {
        let one = self.items.get(&item);
        one.is_some_and(|one| one.at(field, one.created).is_some())
    }

    pub fn created(&self, item: u64) -> Option<DateTime<Utc>> {
        Some(self.items.get(&item)?.created)
    }

    /// Whether the history of any of them is here, also when that is old.
    pub fn has_history(&self) -> bool {
        self.items.values().any(|one| one.has_log)
    }

    /// How many work items have a history that isn't here, is old, or lacks one of these fields.
    /// Counts the parents of sub-tasks too.
    pub fn incomplete(&self, needs: &[Logged]) -> usize {
        self.lacking(self.items.values(), needs)
    }

    /// The same for some of them. Counts the parents of sub-tasks for their sprints.
    pub(crate) fn incomplete_among(&self, items: &[u64], needs: &[Logged]) -> usize {
        let above = items.iter().filter_map(|id| self.items.get(id)?.above);
        let above = above.filter(|_| needs.contains(&Logged::Sprint));
        let items: HashSet<u64> = items.iter().copied().chain(above).collect();
        let items = items.iter().filter_map(|id| self.items.get(id));
        self.lacking(items, needs)
    }

    fn lacking<'a>(&self, items: impl Iterator<Item = &'a One>, needs: &[Logged]) -> usize {
        let needs = needs.iter().filter(|field| !self.absent.contains(field));
        let needs: Vec<&Logged> = needs.collect();
        let lacks = |one: &&One| {
            let known = one.known.as_ref();
            !one.is_fresh
                || known.is_some_and(|known| needs.iter().any(|field| !known.contains(field)))
        };
        items.filter(lacks).count()
    }
}

/// The ids in a list such as `21, 22`.
pub(crate) fn ids_in(list: Option<&str>) -> impl Iterator<Item = &str> {
    let all = list.unwrap_or_default().split(',').map(str::trim);
    all.filter(|id| !id.is_empty())
}

impl One {
    /// Itself, unless it didn't exist at that time or nobody knows what it was. The value of now
    /// says nothing about the past.
    fn at(&self, field: &Logged, at: DateTime<Utc>) -> Option<&One> {
        let known = self.known.as_ref();
        let is_known = known.is_none_or(|all| all.contains(field)) || self.old.contains(field);
        (at >= self.created && (is_known || at >= self.updated)).then_some(self)
    }

    fn now(&self, field: &Logged) -> Option<&Now> {
        let mut all = self.now.iter();
        all.find(|(own, _)| own == field).map(|(_, now)| now)
    }

    /// What a field with one value was after the last change before this moment. `Err` has the
    /// value of now, for a field that never changed.
    fn value(&self, field: &Logged, at: DateTime<Utc>) -> Result<Option<&str>, Option<&Now>> {
        let mut own = self.entries.iter().filter(|it| it.field == *field);
        let Some(first) = own.clone().next() else {
            return Err(self.now(field));
        };
        let last = own.rfind(|it| it.at <= at);
        Ok(last.map_or(first.from.as_deref(), |it| it.to.as_deref()))
    }

    fn last(&self, field: &Logged) -> Option<&Entry> {
        self.entries.iter().rfind(|it| it.field == *field)
    }

    /// Adds a change that Jira doesn't have. Not when the log has it already, because we don't
    /// know at once that it arrived.
    fn add_edit(&mut self, edit: &Edit, fields: &Fields, facts: &Facts) {
        let id = |value: &Value| match value {
            Value::Object(value) => text(&value["id"]),
            value => text(value),
        };
        let at = edit.made;
        match &edit.change {
            Change::Status { from, to, .. } => {
                let (from, to) = (Some(from.id.clone()), Some(to.id.clone()));
                self.add(at, Logged::Status, from, to);
            }
            Change::Assignee { from, to } => {
                let id = |person: &Option<crate::edits::Person>| Some(person.as_ref()?.id.clone());
                self.add(at, Logged::Assignee, id(from), id(to));
            }
            Change::Estimate {
                field, from, to, ..
            } => {
                let text = |number: &Option<f64>| number.map(|it| it.to_string());
                self.add(at, fields.logged(field), text(from), text(to));
            }
            Change::Field {
                field, from, to, ..
            } => match fields.logged(field) {
                Logged::Sprint => {
                    // The edit has only the open one, and the closed ones stay.
                    let (from, to) = (id(from), id(to));
                    let without = |list: Vec<&str>, gone: &Option<String>| -> Vec<String> {
                        let list = list.into_iter().filter(|it| Some(*it) != gone.as_deref());
                        list.map(String::from).collect()
                    };
                    let mut before = match self.last(&Logged::Sprint) {
                        Some(last) => without(ids_in(last.to.as_deref()).collect(), &from),
                        None => {
                            let now = facts.items(field).iter();
                            without(now.map(|it| &*it.id).collect(), &to)
                        }
                    };
                    before.retain(|it| Some(it) != to.as_ref());
                    let with = |one: Option<String>| {
                        let all: Vec<String> = before.iter().cloned().chain(one).collect();
                        (!all.is_empty()).then(|| all.join(", "))
                    };
                    let (from, to) = (with(from), with(to));
                    self.add(at, Logged::Sprint, from, to);
                }
                logged @ (Logged::Estimate(_)
                | Logged::OriginalTime
                | Logged::TimeLeft
                | Logged::Priority) => {
                    // Any other field with an id that starts with `customfield_` is one too.
                    let is_number = |it: &Value| it.is_null() || it.is_number();
                    if logged == Logged::Priority || (is_number(from) && is_number(to)) {
                        self.add(at, logged, id(from), id(to));
                    }
                }
                _ => {}
            },
            Change::Items {
                field,
                add: came,
                remove,
                ..
            } => {
                let logged = fields.logged(field);
                if matches!(logged, Logged::FixVersions | Logged::Components) {
                    for value in remove {
                        self.add(at, logged.clone(), id(value), None);
                    }
                    for value in came {
                        self.add(at, logged.clone(), None, id(value));
                    }
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, at: DateTime<Utc>, field: Logged, from: Option<String>, to: Option<String>) {
        let last = match field {
            Logged::FixVersions | Logged::Components => {
                let id = from.as_ref().or(to.as_ref());
                let mut own = self.entries.iter().filter(|it| it.field == field);
                own.rfind(|it| it.from.as_ref() == id || it.to.as_ref() == id)
            }
            _ => self.last(&field),
        };
        if !last.is_some_and(|last| same(&last.to, &to)) {
            // Someone else can have changed it after this edit was made, and the edit still wins.
            let at = last.map_or(at, |last| at.max(last.at));
            self.entries.push(Entry {
                id: u64::MAX,
                at,
                by: None,
                field,
                from,
                to,
            });
        }
    }

    /// Adds the values of now. Where the log says something else it is a moment behind, so then
    /// they count from the last update.
    fn add_now(&mut self, facts: &Facts, fields: &Fields, index: &Index) {
        if let Some(status) = facts.first("status") {
            let now = || Now::Ids(vec![(status.id.clone(), None)]);
            let same = |last: Option<&str>| last == Some(&*status.id);
            self.set_value(Logged::Status, same, now, || Some(status.id.to_string()));
        }
        if let Some(field) = fields.id(&Logged::Sprint) {
            let sprints = facts.items(field);
            let now = || Now::Ids(sprints.iter().map(|it| (it.id.clone(), None)).collect());
            let same = |last: Option<&str>| {
                let all = || sprints.iter().map(|it| &*it.id);
                ids_in(last).count() == sprints.len()
                    && ids_in(last).all(|id| all().any(|it| it == id))
            };
            self.set_value(Logged::Sprint, same, now, || {
                let ids: Vec<&str> = sprints.iter().map(|it| &*it.id).collect();
                (!ids.is_empty()).then(|| ids.join(", "))
            });
        }
        for (field, fact) in facts.fields() {
            let is_kept = field.starts_with("customfield_")
                || [ORIGINAL, REMAINING, SPENT].contains(&&**field);
            if let Fact::Number(number) = fact
                && is_kept
            {
                let same =
                    |last: Option<&str>| last.and_then(|it| it.parse().ok()) == Some(*number);
                let now = || Now::Number(*number);
                self.set_value(fields.logged(field), same, now, || Some(number.to_string()));
            }
        }
        // Jira hides an estimate from a work type that doesn't have the field, and keeps it in the
        // history. Its own reports leave it out. A time is only taken from the history.
        if self.is_fresh {
            let hidden = self.entries.iter().map(|it| &it.field).filter(|it| {
                matches!(it, Logged::Estimate(_))
                    && fields.id(it).is_some_and(|id| facts.get(id).is_none())
                    && self.last(it).is_some_and(|last| last.to.is_some())
            });
            let hidden: HashSet<Logged> = hidden.cloned().collect();
            self.entries.retain(|it| !hidden.contains(&it.field));
        } else {
            // The ones with a history and nothing now.
            let gone = self.entries.iter().map(|it| &it.field).filter(|it| {
                let is_number = matches!(
                    it,
                    Logged::Estimate(_)
                        | Logged::OriginalTime
                        | Logged::TimeLeft
                        | Logged::TimeSpent
                );
                is_number && fields.id(it).is_some_and(|id| facts.get(id).is_none())
            });
            let gone: HashSet<Logged> = gone.cloned().collect();
            for field in gone {
                self.set_value(field, |last| last.is_none(), || Now::Ids(vec![]), || None);
            }
        }

        let ids = |field: &str| -> Vec<Came> {
            let all = facts.items(field).iter();
            all.map(|it| (it.id.clone(), None, self.updated)).collect()
        };
        let (versions, components) = (ids(FIX_VERSIONS), ids("components"));
        self.set_ids(Logged::FixVersions, versions, |_| true);
        self.set_ids(Logged::Components, components, |_| true);
        // A child came when it was made, and a parent isn't updated when one goes.
        let children = index.children(facts.id).iter().map(|id| {
            let child = index.item(*id);
            let time = |field| match child?.get(field) {
                Some(Fact::Time(time)) => Some(*time),
                _ => None,
            };
            let updated = time("updated").unwrap_or(self.updated);
            (id.to_string().into(), time("created"), updated)
        });
        let children = children.collect();
        // One that isn't here can still be a child.
        let is_elsewhere = |id: &str| id.parse().is_ok_and(|id| index.item(id).is_some());
        self.set_ids(Logged::Child, children, is_elsewhere);
        self.entries.sort_by_key(|entry| entry.at);
    }

    /// Takes `now` when the field never changed. Otherwise adds `text` as a change, unless the
    /// last one has the `same` value.
    fn set_value(
        &mut self,
        field: Logged,
        same: impl Fn(Option<&str>) -> bool,
        now: impl Fn() -> Now,
        text: impl Fn() -> Option<String>,
    ) {
        let Some(last) = self.last(&field) else {
            self.now.push((field, now()));
            return;
        };
        if !same(last.to.as_deref()) {
            let entry = Entry {
                id: u64::MAX,
                at: self.updated.max(last.at),
                by: None,
                field,
                from: last.to.clone(),
                to: text(),
            };
            self.entries.push(entry);
        }
    }

    /// The same for a field with an entry per id. `now` has when each came if it has no entry,
    /// and when it came if the log doesn't have that yet. `is_gone` tells whether one that isn't
    /// in it went away.
    fn set_ids(&mut self, field: Logged, now: Vec<Came>, is_gone: impl Fn(&str) -> bool) {
        // Whether each was there after its last change, and when that was.
        let mut last: HashMap<String, (bool, DateTime<Utc>)> = HashMap::new();
        for entry in self.entries.iter().filter(|it| it.field == field) {
            for (id, is_there) in [(&entry.from, false), (&entry.to, true)] {
                if let Some(id) = id {
                    last.insert(id.clone(), (is_there, entry.at));
                }
            }
        }
        let known = self.known.as_ref();
        let is_known = self.is_fresh && known.is_none_or(|all| all.contains(&field));
        let mut late = Vec::new();
        let mut unchanged = Vec::new();
        for (id, since, updated) in now {
            match last.remove(&*id) {
                None => unchanged.push((id, if is_known { since } else { Some(updated) })),
                Some((true, _)) => {}
                Some((false, at)) => late.push((None, Some(id.to_string()), updated.max(at))),
            }
        }
        for (id, (is_there, at)) in last {
            if is_there && is_gone(&id) {
                late.push((Some(id), None, self.updated.max(at)));
            }
        }
        for (from, to, at) in late {
            self.entries.push(Entry {
                id: u64::MAX,
                at,
                by: None,
                field: field.clone(),
                from,
                to,
            });
        }
        if !unchanged.is_empty() {
            self.now.push((field, Now::Ids(unchanged)));
        }
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// Jira writes 3 as "3" or "3.0".
fn same(a: &Option<String>, b: &Option<String>) -> bool {
    let number = |text: &Option<String>| text.as_ref()?.parse::<f64>().ok();
    a == b || Option::zip(number(a), number(b)).is_some_and(|(a, b)| a == b)
}
