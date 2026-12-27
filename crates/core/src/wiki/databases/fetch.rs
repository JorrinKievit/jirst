//! Gets what is in a database for as long as someone looks at it, and keeps it for offline.

#[cfg(test)]
pub(super) mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value as Json, json};

use super::{Database, EntryEdit, Kind, Layout, Ref, Value, edits, read};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Life, Store,
        calls::databases as calls,
        edits::Why,
        store::databases::{Kept, id_of},
        sync::{COMPARE_EVERY, Halt, MINUTE, Part, RETRY_PART, WikiEvent, WikiSyncer, retry},
    },
};

/// How often to read all entries again when they don't agree.
const ROUNDS: usize = 3;
/// How often to ask for fields that Confluence doesn't have yet.
const ASK_FIELDS: u8 = 10;
/// How often to try a database that is only inside a page.
const TRIES: usize = 5;
/// Confluence can still give the old values just after a change.
const SOON: TimeDelta = TimeDelta::seconds(5);

/// A database that someone looks at.
pub(crate) struct Turn {
    pub due: DateTime<Utc>,
    /// It is the open content, so it stays fresh.
    stays: bool,
    without_fields: u8,
    failures: usize,
}

/// What the copy has of a database.
pub struct DatabaseCopy {
    /// With the changes that Confluence doesn't have yet. `None` when nobody ever opened it in a
    /// browser: until then Confluence doesn't give what is in it.
    pub database: Option<Database>,
    /// Confluence's own views. Their filters aren't shared.
    pub views: Vec<TheirView>,
    /// `false` when someone changed it while it was read. An entry that is gone can be here then.
    pub is_whole: bool,
    pub at: DateTime<Utc>,
    pub edits: Vec<EntryEdit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TheirView {
    pub id: String,
    pub name: String,
    /// `None` for a kind that this version of Jirst doesn't know.
    pub layout: Option<Layout>,
}

impl Store {
    /// What is in a database. `None` until sync asked Confluence. Reads all entries, so not for the
    /// thread of the screen.
    pub fn database(&self, id: u64) -> Result<Option<DatabaseCopy>, StoreError> {
        let Some(mut kept) = self.kept(id)? else {
            return Ok(None);
        };
        let edits = edits::lay_over(self, id, &mut kept)?;
        let database = match &kept.entries {
            None => None,
            Some(entries) => {
                let mut it = Database::read(kept.fields.as_deref(), entries, HashMap::new());
                it.names = self.names_in(&it)?;
                Some(it)
            }
        };
        Ok(Some(DatabaseCopy {
            database,
            views: kept.views.iter().filter_map(view).collect(),
            is_whole: !kept.is_torn,
            at: kept.at,
            edits,
        }))
    }

    /// As far as the copy knows them.
    fn names_in(&self, database: &Database) -> Result<HashMap<Ref, String>, StoreError> {
        let own = titles(database);
        let mut others = HashMap::<String, HashMap<String, String>>::new();
        let mut names = HashMap::new();
        for it in refs(database) {
            if names.contains_key(it) {
                continue;
            }
            let name = match it {
                Ref::Person(id) => self.person(id)?,
                Ref::File(id) => self.file_name(id)?,
                Ref::Page(id) => match id.parse() {
                    Ok(id) => self.content(id)?.map(|it| it.title),
                    Err(_) => None,
                },
                // Its key says it.
                Ref::WorkItem { .. } => None,
                Ref::Entry { id, database: None } => own.get(id).cloned(),
                Ref::Entry {
                    id,
                    database: Some(other),
                } => {
                    if !others.contains_key(other) {
                        let kept = match other.parse() {
                            Ok(other) => self.kept(other)?,
                            Err(_) => None,
                        };
                        let titles = kept.map(|it| {
                            let entries = it.entries.unwrap_or_default();
                            titles(&Database::read(
                                it.fields.as_deref(),
                                &entries,
                                HashMap::new(),
                            ))
                        });
                        others.insert(other.clone(), titles.unwrap_or_default());
                    }
                    others[other].get(id).cloned()
                }
            };
            if let Some(name) = name {
                names.insert(it.clone(), name);
            }
        }
        Ok(names)
    }
}

/// Everything that a cell points to.
fn refs(database: &Database) -> impl Iterator<Item = &Ref> {
    let values = database.entries.iter().flat_map(|it| it.values.values());
    values.flat_map(|it| match it {
        Value::Refs(all) => &all[..],
        _ => &[],
    })
}

/// What entries are called: the first text in them.
fn titles(database: &Database) -> HashMap<String, String> {
    let mut texts = database.fields.iter().filter(|it| it.kind == Kind::Text);
    let Some(first) = texts.next().filter(|_| database.has_fields) else {
        return HashMap::new();
    };
    let title = |it: &super::Entry| match it.value(&first.id) {
        Value::Text { plain, .. } if !plain.is_empty() => Some((it.id.clone(), plain.clone())),
        _ => None,
    };
    database.entries.iter().filter_map(|it| title(it)).collect()
}

fn view(json: &Json) -> Option<TheirView> {
    Some(TheirView {
        id: json["id"].as_str()?.into(),
        name: json["name"].as_str()?.into(),
        layout: match json["type"].as_str()? {
            "table" => Some(Layout::Table),
            "gallery" => Some(Layout::Cards),
            "board" => Some(Layout::Board),
            "calendar" => Some(Layout::Calendar),
            "timeline" => Some(Layout::Timeline),
            _ => None,
        },
    })
}

/// All entries, as one reading gave them.
pub(super) struct Reading {
    pub entries: Vec<Json>,
    is_torn: bool,
    /// Those that no reading had, and that may be gone. They are as the copy had them.
    missed: HashSet<String>,
    requests: usize,
}

impl WikiSyncer {
    /// Someone looks at this database. It `stays` fresh when it is the open content.
    pub(in crate::wiki) fn look_into(&mut self, id: u64, stays: bool) {
        if is_new(id) {
            return;
        }
        // One that was open before can still be here.
        let stays = stays || self.open == Some(id);
        let turn = Turn {
            due: self.now(),
            stays,
            without_fields: 0,
            failures: 0,
        };
        self.databases.insert(id, turn);
        self.wake(Part::Databases);
    }

    /// The window has the focus again. Someone may have opened it in the browser meanwhile.
    pub(in crate::wiki) fn look_again(&mut self, id: u64) {
        if self.databases.contains_key(&id) {
            self.look_into(id, true);
        }
    }

    /// Has what Confluence made of a change of our own come soon.
    pub(super) fn look_soon(&mut self, id: u64) {
        let soon = self.now() + SOON;
        if let Some(turn) = self.databases.get_mut(&id) {
            turn.due = turn.due.min(soon);
            self.wake(Part::Databases);
        }
    }

    /// How long until the next one. `None` when nobody looks at any.
    pub(in crate::wiki) fn databases_due(&self) -> Option<Duration> {
        let now = self.now();
        let soonest = self.databases.values().map(|it| it.due).min()?;
        // Never long, also when the clock of this computer went back.
        let wait = (soonest - now).to_std().unwrap_or_default();
        Some(wait.min(COMPARE_EVERY))
    }

    pub(in crate::wiki) fn fetch_databases(&mut self) -> Result<(), Halt> {
        let open = self.open;
        self.databases
            .retain(|id, it| !it.stays || Some(*id) == open);
        loop {
            let now = self.now();
            let is_due = |it: &Turn| it.due <= now || it.due > now + COMPARE_EVERY;
            let due = self.databases.iter().find(|(_, it)| is_due(it));
            let Some(id) = due.map(|it| *it.0) else {
                return Ok(());
            };
            let next = match self.fetch_database(id) {
                Ok(next) => next,
                Err(Halt::Asked(why)) if why != Asked::SignIn => {
                    let Some(turn) = self.databases.get_mut(&id) else {
                        continue;
                    };
                    turn.failures += 1;
                    let wait = match why {
                        Asked::Offline => retry(turn.failures),
                        _ => RETRY_PART,
                    };
                    let goes_on = turn.stays || turn.failures < TRIES;
                    self.way.tell(WikiEvent::CantOpen(id, why));
                    goes_on.then_some(wait)
                }
                Err(halt) => return Err(halt),
            };
            let now = self.now();
            match (next, self.databases.get_mut(&id)) {
                (Some(wait), Some(turn)) => {
                    turn.due = now + TimeDelta::from_std(wait).unwrap_or(TimeDelta::minutes(5));
                }
                _ => _ = self.databases.remove(&id),
            }
        }
    }

    /// Gets one, and gives how long it stays fresh. `None` when nothing more is to come.
    fn fetch_database(&mut self, id: u64) -> Result<Option<Duration>, Halt> {
        let Some(Reading { requests, .. }) = self.take_entries(id)? else {
            let Some((content, _)) = self.look_anywhere(id)? else {
                let space = self.store.space_of(id)?;
                self.remove(vec![id], space.into_iter().collect())?;
                return Ok(None);
            };
            self.put(&[content])?;
            // It was open before, or it never was. Either way what is here stays.
            let now = self.now();
            self.store.change_kept(id, |kept| {
                if kept.entries.is_none() {
                    kept.at = now;
                }
            })?;
            self.way.tell(WikiEvent::Changed(vec![id]));
            let turn = self.databases.get_mut(&id);
            return Ok(turn.filter(|it| it.stays).map(|_| MINUTE));
        };
        self.way.tell(WikiEvent::Changed(vec![id]));
        let asked = self.databases.get(&id).map_or(0, |it| it.without_fields);
        if asked < ASK_FIELDS {
            let fields = self.unless_gone(|client| calls::fields(client, id))?;
            let views = self.unless_gone(|client| calls::views(client, id))?;
            self.store.change_kept(id, |kept| {
                // Those of last time are better than none.
                kept.fields = fields.filter(|it| !it.is_empty()).or(kept.fields.take());
                kept.views = views.unwrap_or(std::mem::take(&mut kept.views));
            })?;
            self.way.tell(WikiEvent::Changed(vec![id]));
        }
        let kept = self.store.kept(id)?.unwrap_or_default();
        self.meet(people(&kept).iter());
        let is_waiting = kept.fields.is_none() && !kept.entries.iter().flatten().all(is_bare);
        let Some(turn) = self.databases.get_mut(&id) else {
            return Ok(None);
        };
        turn.failures = 0;
        if is_waiting && asked < ASK_FIELDS {
            turn.without_fields += 1;
            return Ok(Some(MINUTE));
        }
        // Each entry is asked again, so a large one comes less often.
        let every = match self.focused {
            true => MINUTE * requests.clamp(1, 10) as u32,
            false => COMPARE_EVERY,
        };
        Ok(turn.stays.then_some(every))
    }

    /// `None` for a 404, which the caller knows the reason of.
    fn unless_gone<T>(
        &mut self,
        call: impl Fn(&crate::api::Client) -> Result<T, crate::api::ApiError>,
    ) -> Result<Option<T>, Halt> {
        match self.ask(call) {
            Err(Halt::Asked(Asked::Gone)) => Ok(None),
            answer => Ok(Some(answer?)),
        }
    }

    /// Reads all entries into the copy, and gives them. `None` when Confluence says that there is no
    /// such database.
    pub(super) fn take_entries(&mut self, id: u64) -> Result<Option<Reading>, Halt> {
        if !self.has_database(id)? {
            return Ok(None);
        }
        let Some(mut all) = self.read_entries(id)? else {
            return Ok(None);
        };
        let now = self.now();
        self.store.change_kept(id, |kept| {
            kept.put_all(std::mem::take(&mut all.entries), all.is_torn, now);
            all.entries = kept.entries.clone().unwrap_or_default();
        })?;
        Ok(Some(all))
    }

    /// The parts of this list go by number. So when someone changes the database meanwhile, an entry
    /// can come twice and another one not at all.
    fn read_entries(&mut self, id: u64) -> Result<Option<Reading>, Halt> {
        let mut known: BTreeMap<String, Json> = BTreeMap::new();
        for it in self
            .store
            .kept(id)?
            .and_then(|it| it.entries)
            .unwrap_or_default()
        {
            known.insert(id_of(&it).into(), it);
        }
        let mut missed_before = None;
        let mut round = 0;
        loop {
            round += 1;
            let mut entries = Vec::<Json>::new();
            let mut places = HashMap::<String, usize>::new();
            let (mut requests, mut has_doubles) = (0, false);
            let mut next = Some(calls::first(id, "entries"));
            while let Some(at) = next {
                let part = match self.part(&at) {
                    Err(Halt::Asked(Asked::Gone)) => return Ok(None),
                    part => part?,
                };
                requests += 1;
                for it in part.items {
                    match places.get(id_of(&it)) {
                        // One without an id counts as unreadable later.
                        Some(at) if !id_of(&it).is_empty() => {
                            has_doubles = true;
                            entries[*at] = it;
                        }
                        _ => {
                            places.insert(id_of(&it).into(), entries.len());
                            entries.push(it);
                        }
                    }
                }
                next = part.next;
                if next.is_some() {
                    self.breathe()?;
                }
            }
            let missed: HashSet<String> = known
                .keys()
                .filter(|it| !places.contains_key(*it))
                .cloned()
                .collect();
            // Nothing slips out of one answer. Out of several it does, but not twice in a row.
            let agree =
                missed.is_empty() || requests == 1 || missed_before.as_ref() == Some(&missed);
            let is_torn = has_doubles || !agree;
            if !is_torn && !missed.is_empty() {
                self.check_sign_in()?;
            }
            if !is_torn || round == ROUNDS {
                let missed = if is_torn { missed } else { HashSet::new() };
                entries.extend(missed.iter().filter_map(|it| known.remove(it)));
                return Ok(Some(Reading {
                    entries,
                    is_torn,
                    missed,
                    requests,
                }));
            }
            missed_before = Some(missed);
            for it in entries {
                known.insert(id_of(&it).into(), it);
            }
        }
    }

    /// These entries as they are now, without the ones that are gone.
    pub(super) fn entries_now(
        &mut self,
        id: u64,
        wanted: &[String],
    ) -> Result<Result<HashMap<String, Json>, Why>, Halt> {
        if !self.has_database(id)? {
            return Ok(Err(Why::DatabaseGone));
        }
        let kept = self.store.kept(id)?.and_then(|it| it.entries);
        let requests = kept.map_or(0, |it| it.len()) / calls::MOST + 1;
        let mut left: Vec<String> = wanted.to_vec();
        if wanted.len() > requests {
            let Some(all) = self.take_entries(id)? else {
                return Ok(Err(Why::DatabaseGone));
            };
            let here: HashSet<&str> = all.entries.iter().map(id_of).collect();
            left.retain(|it| !here.contains(&**it) || all.missed.contains(it));
        }
        let (mut some, mut gone) = (Vec::new(), Vec::new());
        for it in left {
            match self.unless_gone(|client| calls::entry(client, id, &it))? {
                Some(entry) => some.push(entry),
                None => gone.push(it),
            }
        }
        if !gone.is_empty() && self.is_database_gone(id)? {
            return Ok(Err(Why::DatabaseGone));
        }
        let now = self.now();
        Ok(Ok(self.store.take_some(id, some, &gone, wanted, now)?))
    }

    /// Whether the copy has it. The store keeps nothing about content that isn't there.
    fn has_database(&mut self, id: u64) -> Result<bool, Halt> {
        if self.store.known_kind(id)?.is_none() {
            self.refresh(id)?;
        }
        Ok(self.store.known_kind(id)?.is_some())
    }

    fn is_database_gone(&mut self, id: u64) -> Result<bool, Halt> {
        let found = self.look_anywhere(id)?;
        Ok(found.is_none_or(|(it, _)| it.status == Life::Trashed))
    }
}

/// Without a value in any field, so there may be no fields at all.
fn is_bare(entry: &Json) -> bool {
    entry["values"].as_object().is_none_or(|it| it.is_empty())
}

fn people(kept: &Kept) -> HashSet<String> {
    let entries = kept.entries.iter().flatten();
    let cells = entries.flat_map(|it| it["values"].as_object()).flatten();
    let mut people = HashSet::new();
    for (_, cell) in cells.filter(|(_, it)| it["type"] == "user") {
        if let Value::Refs(all) = read::value(cell) {
            people.extend(all.iter().map(|it| it.id().into_owned()));
        }
    }
    people
}

/// A new entry with nothing in the fields that nobody filled in.
pub(super) fn blank(kept: &Kept, id: &str) -> Json {
    let fields = kept.fields.iter().flatten();
    let cells = fields.filter_map(|it| {
        let kind = it["type"].as_str()?;
        let empty = match kind {
            "text" | "aiSummary" => json!({"type": kind, "plain": null, "rich": null}),
            _ => json!({"type": kind, "value": null}),
        };
        Some((it["id"].as_str()?.to_string(), empty))
    });
    let cells: serde_json::Map<String, Json> = cells.collect();
    json!({"id": id, "values": cells})
}
