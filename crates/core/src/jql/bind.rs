//! Looks up the names, dates and functions of a query.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, Utc, Weekday};
use chrono_tz::Tz;
use serde_json::Value as Json;

use super::{
    Clause, DEEPEST, Op, Order, Query, Value,
    dates::Clock,
    eval::{Bound, Comparison, Condition, Point, SortBy, split_key},
    parse,
};
use crate::{
    board::Sprint,
    details::type_of,
    duration::WorkTime,
    facts::{Facts, Index, Named, date},
    log::STORY_POINTS,
    model::{RefKind, Reference},
    store::{Store, StoreError},
    sync::chosen_spaces,
};

/// Filters in filters can multiply. More than this in one query is Jira's work.
const MOST_FILTERS: usize = 100;

/// What names in a query refer to. Made from the references in the store.
#[derive(Default)]
pub struct Names {
    fields: List,
    statuses: List,
    work_types: List,
    priorities: List,
    spaces: List,
    versions: List,
    components: List,
    sprints: List,
    filters: List,
    boards: List,
    link_types: List,
    dashboards: List,
    goals: List,
    atlassian_projects: List,
    account_id: Arc<str>,
    zone: Option<Tz>,
    week_start: Option<Weekday>,
    work_time: WorkTime,
    /// The local copy holds only the spaces that someone chose.
    only_some_spaces: bool,
}

#[derive(Clone, Copy)]
pub struct WorkType<'a> {
    pub id: &'a str,
    /// What the screen calls it now. Old work items can have another name for it.
    pub name: &'a str,
    /// Jira's own name, whatever language the site is in. The others have the name they got.
    pub jql_name: &'a str,
    pub is_subtask: bool,
    pub is_epic: bool,
}

/// Jirst can't answer this.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
#[error("only Jira can answer this")]
pub struct NotLocal {
    /// The piece that Jira has to look at, such as `membersOf()`. Show it, but don't log it.
    pub part: String,
}

/// Without the part, because it can hold a name from Jira.
impl fmt::Debug for NotLocal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NotLocal(***)")
    }
}

/// Things of one kind, in Jira's order.
#[derive(Default)]
struct List {
    all: Vec<Thing>,
    by_id: HashMap<Arc<str>, usize>,
}

struct Thing {
    id: Arc<str>,
    /// What JQL calls it, in lower case.
    names: Vec<String>,
    /// The first of those as Jira writes it.
    name: String,
    /// What the screen calls it.
    shown: String,
    json: Json,
}

impl List {
    fn load(store: &Store, kind: RefKind) -> Result<List, StoreError> {
        let mut all = Vec::new();
        for reference in store.references_in_order(kind)? {
            let json = reference.json;
            let names = match kind {
                RefKind::Field => {
                    let names = json["clauseNames"].as_array().into_iter().flatten();
                    names.filter_map(Json::as_str).collect::<Vec<_>>()
                }
                // JQL doesn't know the names that Jira translates for the screen.
                _ => vec![json["untranslatedName"].as_str().unwrap_or(&reference.name)],
            };
            let key = json["key"].as_str().filter(|_| kind == RefKind::Space);
            let name = names.first().unwrap_or(&"").to_string();
            let names = names.into_iter().chain(key).map(str::to_lowercase);
            all.push(Thing {
                id: reference.id.into(),
                names: names.collect(),
                name,
                shown: reference.name,
                json,
            });
        }
        let by_id = all.iter().enumerate().map(|(at, it)| (it.id.clone(), at));
        let by_id = by_id.collect();
        Ok(List { all, by_id })
    }

    fn by_id(&self, id: &str) -> Option<&Thing> {
        Some(&self.all[*self.by_id.get(id)?])
    }

    /// Everything with this id or name. Several things can have the same name.
    /// `None` without any, and when it is the id of one and the name of another. Also when
    /// several have this name in other capitals: then Jira sometimes finds only one of them.
    fn find(&self, text: &str) -> Option<Vec<&Thing>> {
        let name = text.to_lowercase();
        let named: Vec<_> = self
            .all
            .iter()
            .filter(|it| it.names.contains(&name))
            .collect();
        match self.by_id(text) {
            None if named.is_empty() => None,
            None if named.len() > 1 && named.iter().any(|it| it.name != text) => None,
            None => Some(named),
            Some(one) if named.iter().all(|it| it.id == one.id) => Some(vec![one]),
            Some(_) => None,
        }
    }

    fn find_one(&self, text: &str) -> Option<&Thing> {
        match self.find(text)?.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }
}

impl Names {
    pub fn load(store: &Store, account_id: &str) -> Result<Names, StoreError> {
        let list = |kind| List::load(store, kind);
        Ok(Names {
            fields: list(RefKind::Field)?,
            statuses: list(RefKind::Status)?,
            work_types: list(RefKind::WorkType)?,
            priorities: list(RefKind::Priority)?,
            spaces: list(RefKind::Space)?,
            versions: list(RefKind::Version)?,
            components: list(RefKind::Component)?,
            sprints: list(RefKind::Sprint)?,
            filters: list(RefKind::Filter)?,
            boards: list(RefKind::Board)?,
            link_types: list(RefKind::LinkType)?,
            dashboards: list(RefKind::Dashboard)?,
            goals: list(RefKind::Goal)?,
            atlassian_projects: list(RefKind::AtlassianProject)?,
            account_id: account_id.into(),
            zone: store.time_zone()?,
            week_start: store.week_start()?,
            work_time: store.work_time()?,
            only_some_spaces: chosen_spaces(store)?.is_some(),
        })
    }

    /// What the screen calls something in one of the lists of the site, and what Jira says about it.
    pub fn thing(&self, kind: RefKind, id: &str) -> Option<(&str, &Json)> {
        let it = self.list(kind).by_id(id)?;
        Some((&it.shown, &it.json))
    }

    /// The ids of everything in such a list, in Jira's order, with what Jira says about each.
    pub fn things(&self, kind: RefKind) -> impl Iterator<Item = (&str, &Json)> {
        self.list(kind).all.iter().map(|it| (&*it.id, &it.json))
    }

    fn list(&self, kind: RefKind) -> &List {
        match kind {
            RefKind::Space => &self.spaces,
            RefKind::Board => &self.boards,
            RefKind::Filter => &self.filters,
            RefKind::Status => &self.statuses,
            RefKind::Field => &self.fields,
            RefKind::WorkType => &self.work_types,
            RefKind::Priority => &self.priorities,
            RefKind::Version => &self.versions,
            RefKind::Component => &self.components,
            RefKind::Sprint => &self.sprints,
            RefKind::LinkType => &self.link_types,
            RefKind::Dashboard => &self.dashboards,
            RefKind::Goal => &self.goals,
            RefKind::AtlassianProject => &self.atlassian_projects,
        }
    }

    pub(crate) fn only_some_spaces(&self) -> bool {
        self.only_some_spaces
    }

    pub(crate) fn work_types(&self) -> impl Iterator<Item = WorkType<'_>> {
        self.work_types.all.iter().map(work_type)
    }

    pub fn work_type(&self, id: &str) -> Option<WorkType<'_>> {
        self.work_types.by_id(id).map(work_type)
    }

    /// From 0 for the highest to 4 for the lowest. Goes by Jira's icon, because sites rename
    /// priorities, and by the place in the list for icons of their own.
    pub fn priority_level(&self, id: &str) -> Option<usize> {
        let icon = self.priorities.by_id(id)?.json["iconUrl"].as_str();
        let icon = icon.and_then(|url| url.rsplit('/').next()?.split(['.', '_']).next());
        Some(match icon {
            Some("highest" | "blocker") => 0,
            Some("high" | "critical" | "major") => 1,
            Some("medium") => 2,
            Some("low" | "minor") => 3,
            Some("lowest" | "trivial") => 4,
            _ => match self.priorities.all.len() - 1 {
                0 => 2,
                last => (self.priority_place(id)? * 4 + last / 2) / last,
            },
        })
    }

    /// The id of the field that a query calls this. `None` when several are called that.
    pub fn field_called(&self, name: &str) -> Option<Arc<str>> {
        self.field(name).map(|(id, _)| id)
    }

    /// What the screen calls a status.
    pub fn status_name(&self, id: &str) -> Option<&str> {
        Some(&self.statuses.by_id(id)?.shown)
    }

    /// Jira's key for one of its three kinds of statuses: `new`, `indeterminate` or `done`.
    pub fn status_category(&self, status: &str) -> Option<&str> {
        self.statuses.by_id(status)?.json["statusCategory"]["key"].as_str()
    }

    /// Whether Jira counts this status as done.
    pub fn is_done(&self, status: &str) -> bool {
        self.statuses.by_id(status).is_some_and(is_done)
    }

    /// The ids of the statuses that Jira counts as done.
    pub(crate) fn done_statuses(&self) -> impl Iterator<Item = &str> {
        let all = self.statuses.all.iter();
        all.filter(|it| is_done(it)).map(|it| &*it.id)
    }

    /// Whether a sprint is over. `None` for one that isn't in the list.
    pub fn is_closed(&self, sprint: &str) -> Option<bool> {
        Some(self.sprints.by_id(sprint)?.json["state"] == "closed")
    }

    /// One of the list of sprints.
    pub fn sprint(&self, id: &str) -> Option<Sprint> {
        let sprint = self.sprints.by_id(id)?;
        Sprint::of(&sprint.id, &sprint.shown, &sprint.json)
    }

    /// All that Jirst knows, with whether they are over: first the closed ones, then the active and
    /// the future ones, each by their start. The list itself is in the order in which sync found
    /// them.
    pub fn sprints(&self) -> Vec<(Sprint, bool)> {
        let all = self.sprints.all.iter().filter_map(|it| {
            let sprint = Sprint::of(&it.id, &it.shown, &it.json)?;
            Some((sprint, it.json["state"] == "closed"))
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|(it, is_closed)| (!is_closed, !it.active, it.start.is_none(), it.start));
        all
    }

    /// The released versions with a date: their name, day and the id of their space.
    pub(crate) fn released(&self) -> impl Iterator<Item = (&str, NaiveDate, String)> {
        let all = self.versions.all.iter();
        all.filter(|it| it.json["released"] == true)
            .filter_map(|it| {
                let day = date(it.json["releaseDate"].as_str()?)?;
                Some((&*it.shown, day, id_in(&it.json["projectId"])?))
            })
    }

    /// The versions of a space with what Jira says about them, in its order.
    pub fn versions_of(&self, space: &str) -> impl Iterator<Item = (&str, &Json)> {
        let all = self.versions.all.iter();
        let here = move |it: &&Thing| id_in(&it.json["projectId"]).as_deref() == Some(space);
        all.filter(here).map(|it| (&*it.id, &it.json))
    }

    /// The versions that are still to come, with the ids of their spaces and what Jira says about
    /// them, in its order.
    pub(crate) fn unreleased(&self) -> impl Iterator<Item = (&str, &str, String, &Json)> {
        let all = self.versions.all.iter();
        all.filter(|it| it.json["released"] != true && it.json["archived"] != true)
            .filter_map(|it| Some((&*it.id, &*it.shown, id_in(&it.json["projectId"])?, &it.json)))
    }

    /// Whether the space with this id has its own work types and fields.
    pub fn is_team_managed(&self, space: &str) -> bool {
        let space = self.spaces.by_id(space);
        space.is_some_and(|space| space.json["simplified"] == true)
    }

    /// The first day of a week on this site. Monday while it isn't known.
    pub fn week_start(&self) -> Weekday {
        self.week_start.unwrap_or(Weekday::Mon)
    }

    /// Every field of this site, in Jira's order.
    pub fn fields(&self) -> Vec<Reference> {
        let all = self.fields.all.iter().map(|it| Reference {
            kind: RefKind::Field,
            id: it.id.to_string(),
            name: it.shown.clone(),
            json: it.json.clone(),
        });
        all.collect()
    }

    /// Whether this is Jira's own link type for work that has to wait for other work. Sites can
    /// change its words, and rarely do. Jira doesn't translate them.
    pub(crate) fn is_blocks(&self, link_type: &str) -> bool {
        let kind = self.link_types.by_id(link_type);
        kind.is_some_and(|kind| kind.name.eq_ignore_ascii_case("blocks"))
    }

    pub fn is_released(&self, version: &str) -> bool {
        let version = self.versions.by_id(version);
        version.is_some_and(|version| version.json["released"] == true)
    }

    /// The start and release date of a version.
    pub fn version_dates(&self, id: &str) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let version = self.versions.by_id(id);
        let day = |name: &str| date(version?.json[name].as_str()?);
        (day("startDate"), day("releaseDate"))
    }

    /// The level of each work type: 1 for an epic, 0 for a story and -1 for a sub-task.
    pub fn levels(&self) -> HashMap<&str, i64> {
        let level = |it: &Thing| it.json["hierarchyLevel"].as_i64().unwrap_or_default();
        let all = self.work_types.all.iter();
        all.map(|it| (&*it.id, level(it))).collect()
    }

    /// The place in Jira's list, which starts with the highest.
    pub(crate) fn priority_place(&self, id: &str) -> Option<usize> {
        self.priorities.by_id.get(id).copied()
    }

    /// Its name in JQL.
    pub fn highest_priority(&self) -> Option<&str> {
        Some(&self.priorities.all.first()?.name)
    }

    /// As a site sets it, such as `#d04437`.
    pub(crate) fn priority_colour(&self, id: &str) -> Option<&str> {
        self.priorities.by_id(id)?.json["statusColor"].as_str()
    }

    /// Id and name of every priority, the highest first.
    pub fn priorities(&self) -> impl Iterator<Item = (&str, &str)> {
        self.priorities.all.iter().map(|it| (&*it.id, &*it.shown))
    }

    /// The id of the field that holds the sprints.
    pub fn sprint_field(&self) -> Option<&str> {
        let is_sprint = |it: &&Thing| {
            let custom = it.json["schema"]["custom"].as_str();
            custom.and_then(custom_kind) == Some(Kind::Sprint)
        };
        Some(&self.fields.all.iter().find(is_sprint)?.id)
    }

    /// What Jira says about the values of a field. Null for one that isn't in the list.
    pub(crate) fn field_schema(&self, id: &str) -> &Json {
        self.fields
            .by_id(id)
            .map_or(&Json::Null, |field| &field.json["schema"])
    }

    /// The id of the first field with this type, such as `gh-sprint`.
    pub fn field_of_type(&self, custom: &str) -> Option<&str> {
        let mut all = self.fields.all.iter();
        let field = all.find(|it| type_of(&it.json["schema"]) == custom)?;
        Some(&field.id)
    }

    /// The ids of the fields with story points, of which the log keeps the history.
    pub(crate) fn story_points(&self) -> impl Iterator<Item = &str> {
        STORY_POINTS.into_iter().filter_map(|is_it| {
            let mut all = self.fields.all.iter();
            let field = all.find(|it| {
                let name = it.json["untranslatedName"].as_str();
                is_it(type_of(&it.json["schema"]), name.unwrap_or(&it.shown))
            })?;
            Some(&*field.id)
        })
    }

    /// The id of the field with the short name that epics of company-managed spaces used to have.
    pub fn epic_name_field(&self) -> Option<&str> {
        self.field_of_type("gh-epic-label")
    }

    /// A space, by its id.
    pub fn space(&self, id: &str) -> Option<Named> {
        let space = self.spaces.by_id(id)?;
        Some(Named {
            id: space.id.clone(),
            name: space.shown.as_str().into(),
        })
    }

    /// The id of the field with the colour of an epic.
    pub fn colour_field(&self) -> Option<&str> {
        self.field_of_type("jsw-issue-color")
    }

    /// The id of the field with branches, commits and pull requests.
    pub fn development_field(&self) -> Option<&str> {
        self.field_of_type(crate::development::FIELD_TYPE)
    }

    /// The id of the field with what agents do. `None` on a site without agents.
    pub fn sessions_field(&self) -> Option<&str> {
        self.field_of_type(crate::agents::FIELD_TYPE)
    }

    /// Whether only Jira reads what is in this field, such as the rank.
    pub fn is_code(&self, id: &str) -> bool {
        crate::details::LEFT_OUT_TYPES.contains(&type_of(self.field_schema(id)))
    }

    /// The field with the order that everyone shares.
    pub fn rank_field(&self) -> Option<&str> {
        self.field_of_type("gh-lexo-rank")
    }

    /// "Category", which only business spaces have.
    pub fn category_field(&self) -> Option<&str> {
        self.field_of_type("jwm-category")
    }

    /// The id of the field that flags a work item. Many fields have its type, so it goes by the
    /// English name, whatever the site calls it.
    pub fn flag_field(&self) -> Option<&str> {
        let is_flag = |it: &&Thing| {
            let name = it.json["untranslatedName"].as_str().unwrap_or(&it.shown);
            name == "Flagged" && type_of(&it.json["schema"]) == "multicheckboxes"
        };
        Some(&self.fields.all.iter().find(is_flag)?.id)
    }

    /// The id of every type of link, with what Jira says about it, such as its name and what it is
    /// called on each side.
    pub fn link_types(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.link_types.all.iter().map(|it| (&*it.id, &it.json))
    }

    /// How long a day and a week of work are on this site.
    pub fn work_time(&self) -> WorkTime {
        self.work_time
    }

    /// What the screen calls a field.
    pub fn field_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.fields.by_id(id).map_or(id, |field| &field.shown)
    }

    /// The id of a field and how to compare it. `None` when two fields have this name.
    fn field(&self, name: &str) -> Option<(Arc<str>, Kind)> {
        let name = name.to_lowercase();
        let mut found = self.fields.all.iter().filter(|it| it.names.contains(&name));
        let first = found.next();
        if found.next().is_some() {
            return None;
        }
        let Some(field) = first else {
            // Jira knows these, but doesn't list them.
            let kind = match &*name {
                "filter" | "savedfilter" | "request" | "searchrequest" => Kind::Filter,
                "parentepic" => Kind::ParentEpic,
                "hierarchylevel" => Kind::Level,
                _ => return None,
            };
            return Some((name.into(), kind));
        };
        Some((field.id.clone(), Kind::of(&field.id, &field.json)?))
    }

    /// How to compare a field, by its id. `None` when Jirst can't.
    pub(crate) fn kind_of(&self, id: &str) -> Option<Kind> {
        let field = self.fields.by_id(id);
        Kind::of(id, field.map_or(&Json::Null, |it| &it.json))
    }

    /// The id of the only field with this name, also of a field that Jirst can't compare.
    pub(crate) fn field_id(&self, name: &str) -> Option<(&str, Option<Kind>)> {
        let name = name.to_lowercase();
        let mut found = self.fields.all.iter().filter(|it| it.names.contains(&name));
        let field = found.next().filter(|_| found.next().is_none())?;
        Some((&field.id, Kind::of(&field.id, &field.json)))
    }

    /// Id, name and what Jira says about every field.
    pub(crate) fn known_fields(&self) -> impl Iterator<Item = (&str, &str, &Json)> {
        let all = self.fields.all.iter();
        all.map(|it| (&*it.id, &*it.shown, &it.json))
    }

    /// Everything of this kind that has a list on this site, in Jira's order.
    pub(crate) fn entries(&self, kind: Kind) -> Vec<Entry<'_>> {
        let list = match kind {
            Kind::Status => &self.statuses,
            Kind::WorkType => &self.work_types,
            Kind::Priority => &self.priorities,
            Kind::Space => &self.spaces,
            Kind::Version { .. } => &self.versions,
            Kind::Component => &self.components,
            Kind::Sprint => &self.sprints,
            Kind::Filter => &self.filters,
            Kind::Goal => &self.goals,
            Kind::AtlassianProject => &self.atlassian_projects,
            Kind::Category => return self.categories(),
            _ => return Vec::new(),
        };
        let mut all = Vec::with_capacity(list.all.len());
        for it in &list.all {
            all.push(Entry {
                id: &it.id,
                jql_name: &it.name,
                name: &it.shown,
                space: self.space_of(kind, it),
            });
        }
        all
    }

    fn categories(&self) -> Vec<Entry<'_>> {
        let all = [("2", "new", "To Do"), ("4", "indeterminate", "In Progress")];
        let all = all.into_iter().chain([("3", "done", "Done")]);
        let entry = |(id, key, jql_name)| {
            let mut all = self
                .statuses
                .all
                .iter()
                .map(|it| &it.json["statusCategory"]);
            let name = all.find(|it| it["key"] == key);
            let name = name.and_then(|it| it["name"].as_str());
            Entry {
                id,
                jql_name,
                name: name.unwrap_or(jql_name),
                space: None,
            }
        };
        all.map(entry).collect()
    }

    /// The key of the space that something belongs to.
    fn space_of<'n>(&'n self, kind: Kind, it: &'n Thing) -> Option<&'n str> {
        if kind == Kind::Space {
            return it.json["key"].as_str();
        }
        if kind == Kind::Sprint {
            let board = self.boards.by_id(&id_in(&it.json["boardId"])?)?;
            return board.json["location"]["projectKey"].as_str();
        }
        let id = id_in(&it.json["projectId"]).or(id_in(&it.json["scope"]["project"]["id"]))?;
        self.spaces.by_id(&id)?.json["key"].as_str()
    }

    /// The id of the category that a status is in, as in [`Names::entries`].
    pub(crate) fn category_of(&self, status: &str) -> Option<&'static str> {
        category(self.statuses.by_id(status)?.json["statusCategory"]["key"].as_str()?)
    }

    /// The ids that a value in a query stands for. `None` when only Jira can tell.
    pub(crate) fn ids(
        &self,
        index: &Index,
        field: &str,
        kind: Kind,
        value: &Value,
    ) -> Option<Vec<Arc<str>>> {
        self.binder(index, Utc::now()).ids(field, kind, value)
    }

    /// The moment that a value in a query stands for, and the day it is on.
    pub(crate) fn moment(
        &self,
        value: &Value,
        now: DateTime<Utc>,
    ) -> Option<(DateTime<Utc>, NaiveDate)> {
        let clock = Clock {
            now,
            zone: self.zone(),
            week_start: self.week_start.or(Some(Weekday::Mon)),
        };
        let at = match value {
            Value::Function { name, args } => clock.function(name, args)?,
            value => clock.written(text(value)?)?.at,
        };
        Some((at, clock.day(at)))
    }

    /// The time zone in which Jira reads dates. UTC while it isn't known.
    pub fn zone(&self) -> Tz {
        self.zone.unwrap_or(Tz::UTC)
    }

    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    fn clock(&self, now: DateTime<Utc>) -> Option<Clock> {
        Some(Clock {
            now,
            zone: self.zone?,
            week_start: self.week_start,
        })
    }

    fn binder<'a>(&'a self, index: &'a Index, now: DateTime<Utc>) -> Binder<'a> {
        Binder {
            names: self,
            index,
            clock: self.clock(now),
            depth: 0,
            open_filters: Vec::new(),
            filters: 0,
            lent: Vec::new(),
        }
    }
}

/// Something that a query can name.
pub(crate) struct Entry<'a> {
    pub id: &'a str,
    /// What JQL calls it.
    pub jql_name: &'a str,
    /// What the screen calls it.
    pub name: &'a str,
    /// The key of the only space that has it, or of the space itself.
    pub space: Option<&'a str>,
}

/// Jira gives some ids as a number.
fn id_in(value: &Json) -> Option<String> {
    match value {
        Json::String(id) => Some(id.clone()),
        Json::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// The id of a status category by its id, key or name.
pub(crate) fn category(text: &str) -> Option<&'static str> {
    Some(match &*text.to_lowercase() {
        "2" | "new" | "to do" => "2",
        "4" | "indeterminate" | "in progress" => "4",
        "3" | "done" => "3",
        _ => return None,
    })
}

impl Kind {
    /// How to compare a field. `None` when Jirst can't.
    pub(crate) fn of(id: &str, json: &Json) -> Option<Kind> {
        Some(match (id, json["schema"]["custom"].as_str()) {
            ("status", _) => Kind::Status,
            ("statusCategory", _) => Kind::Category,
            ("issuetype", _) => Kind::WorkType,
            ("priority", _) => Kind::Priority,
            ("resolution", _) => Kind::Resolution,
            ("project", _) => Kind::Space,
            ("assignee" | "reporter" | "creator", _) => Kind::Person,
            ("fixVersions" | "versions", _) => Kind::Version { custom: false },
            ("components", _) => Kind::Component,
            ("labels", _) => Kind::Label,
            ("created" | "updated" | "resolutiondate", _) => Kind::Time,
            ("duedate", _) => Kind::Day,
            ("parent", _) => Kind::Parent,
            ("issuekey", _) => Kind::Key,
            ("summary", _) => Kind::Summary,
            (_, Some(custom)) => custom_kind(custom)?,
            _ => return None,
        })
    }
}

/// Other custom fields can have values that Jira finds in another way than it shows them.
fn custom_kind(custom: &str) -> Option<Kind> {
    let greenhopper = custom.strip_prefix("com.pyxis.greenhopper.jira:");
    let system = custom.strip_prefix("com.atlassian.jira.plugin.system.customfieldtypes:");
    Some(match (system, greenhopper) {
        (Some("userpicker"), _) => Kind::Person,
        (Some("version" | "multiversion"), _) => Kind::Version { custom: true },
        (Some("labels"), _) => Kind::Label,
        (
            Some("select" | "radiobuttons" | "multiselect" | "multicheckboxes" | "jwm-category"),
            _,
        ) => Kind::Option,
        (Some("goals"), _) => Kind::Goal,
        (Some("atlas-project"), _) => Kind::AtlassianProject,
        (Some("float"), _) => Kind::Number,
        (Some("datepicker"), _) => Kind::Day,
        (Some("datetime"), _) => Kind::Time,
        (_, Some("gh-sprint")) => Kind::Sprint,
        (_, Some("gh-epic-status")) => Kind::Option,
        (_, Some("jsw-story-points")) => Kind::Number,
        (_, Some("gh-lexo-rank")) => Kind::Rank,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Status,
    Category,
    WorkType,
    Level,
    Priority,
    Resolution,
    Space,
    Person,
    Version {
        custom: bool,
    },
    Component,
    Label,
    Option,
    Number,
    Time,
    Day,
    Sprint,
    Parent,
    ParentEpic,
    Key,
    Filter,
    Goal,
    AtlassianProject,
    /// Only for sorting.
    Summary,
    /// Only for sorting.
    Rank,
}

impl Query {
    pub fn bind(
        &self,
        names: &Names,
        index: &Index,
        now: DateTime<Utc>,
    ) -> Result<Bound, NotLocal> {
        let mut binder = names.binder(index, now);
        let condition = match &self.clause {
            Some(clause) => binder.clause(clause, false)?,
            None => Condition::All(Vec::new()),
        };
        let lent = std::mem::take(&mut binder.lent);
        let order = match self.order.as_slice() {
            [] => binder.lent_order(&lent)?,
            order => order,
        };
        let order = order.iter().map(|order| {
            let (by, down) = binder.sort_by(&order.field)?;
            Ok((by, order.descending.unwrap_or(down)))
        });
        let order = order.collect::<Result<_, _>>()?;
        Ok(Bound { condition, order })
    }

    /// Whether it goes by rank before anything else, also when only Jira can answer the rest.
    pub fn is_by_rank(&self, names: &Names) -> bool {
        let first = self.order.first();
        first.is_some_and(|order| {
            let kind = names.field(&order.field).map(|(_, kind)| kind);
            kind == Some(Kind::Rank) && order.descending != Some(true)
        })
    }
}

impl Bound {
    /// Finds everything, in the order of this field with ranks.
    pub(crate) fn by_rank(field: &str, names: &Names) -> Bound {
        let types = names.work_types.all.iter().filter(|it| is_subtask(it));
        let by = SortBy::Rank {
            field: field.into(),
            subtask_types: types.map(|it| it.id.clone()).collect(),
        };
        Bound {
            condition: Condition::All(Vec::new()),
            order: vec![(by, false)],
        }
    }

    pub(crate) fn is_by_rank(&self) -> bool {
        matches!(self.order.first(), Some((SortBy::Rank { .. }, false)))
    }
}

struct Binder<'a> {
    names: &'a Names,
    index: &'a Index,
    /// `None` while the time zone is unknown.
    clock: Option<Clock>,
    depth: usize,
    /// The filters we are inside of.
    open_filters: Vec<Arc<str>>,
    filters: usize,
    /// The different `ORDER BY`s of the filters in the query.
    lent: Vec<Vec<Order>>,
}

fn not_local<T>(part: impl Into<String>) -> Result<T, NotLocal> {
    Err(NotLocal { part: part.into() })
}

/// What to call a value in a message.
fn part(value: &Value) -> String {
    match value {
        Value::Word(text) | Value::Quoted(text) => text.clone(),
        Value::Empty => "EMPTY".into(),
        Value::List(_) => "()".into(),
        Value::Function { name, .. } => format!("{name}()"),
    }
}

/// The values of a term, without lists in lists.
pub(crate) fn flat<'v>(value: &'v Value, all: &mut Vec<&'v Value>) {
    match value {
        Value::List(list) => list.iter().for_each(|value| flat(value, all)),
        value => all.push(value),
    }
}

impl<'a> Binder<'a> {
    /// `not` is what the `NOT`s around it add up to. Jira turns operators around instead of
    /// the result, so an empty field doesn't match `NOT labels = a` either.
    fn clause(&mut self, clause: &Clause, not: bool) -> Result<Condition, NotLocal> {
        if self.depth == DEEPEST {
            return not_local("()");
        }
        self.depth += 1;
        let mut each = |parts: &[Clause]| -> Result<Vec<_>, _> {
            parts.iter().map(|part| self.clause(part, not)).collect()
        };
        let bound = match clause {
            Clause::And(parts) if not => Condition::Any(each(parts)?),
            Clause::Or(parts) if not => Condition::All(each(parts)?),
            Clause::And(parts) => Condition::All(each(parts)?),
            Clause::Or(parts) => Condition::Any(each(parts)?),
            Clause::Not(part) => self.clause(part, !not)?,
            Clause::History { word, .. } => return not_local(*word),
            Clause::Term { field, op, value } => self.term(field, *op, value, not)?,
        };
        self.depth -= 1;
        Ok(bound)
    }

    fn term(
        &mut self,
        name: &str,
        op: Op,
        value: &Value,
        not: bool,
    ) -> Result<Condition, NotLocal> {
        let Some((field, kind)) = self.names.field(name) else {
            return not_local(name);
        };
        if matches!(kind, Kind::Summary | Kind::Rank) {
            return not_local(name);
        }
        let without = match op {
            Op::Like => return not_local("~"),
            Op::NotLike => return not_local("!~"),
            Op::Less | Op::More | Op::AtMost | Op::AtLeast => {
                return self.compare(field, kind, turned(op, not), value);
            }
            Op::Equal | Op::In | Op::Is => false,
            Op::NotEqual | Op::NotIn | Op::IsNot => true,
        };
        let mut values = Vec::new();
        match (op, value) {
            (Op::Is | Op::IsNot, Value::Empty) => values.push(value),
            (Op::Is | Op::IsNot, _) => return not_local("IS"),
            (Op::Equal | Op::NotEqual, Value::List(_)) => return not_local("()"),
            _ => flat(value, &mut values),
        }
        // Jira is picky about these: `sprint = openSprints()` finds nothing.
        if matches!(op, Op::Equal | Op::NotEqual)
            && let Value::Function { name, .. } = value
            && LISTS.iter().any(|list| list.eq_ignore_ascii_case(name))
        {
            return not_local(part(value));
        }
        if kind == Kind::Filter {
            return self.filters(&values, without, not);
        }
        let not = without != not;

        let or_empty = values.iter().any(|value| match value {
            Value::Empty => true,
            // Another name for an empty resolution.
            Value::Word(text) | Value::Quoted(text) => {
                kind == Kind::Resolution && text.eq_ignore_ascii_case("unresolved")
            }
            _ => false,
        });
        let empty_is_odd = matches!(
            kind,
            Kind::Key | Kind::ParentEpic | Kind::Space | Kind::Level
        );
        if or_empty && empty_is_odd {
            return not_local("EMPTY");
        }
        values.retain(|value| match value {
            Value::Empty => false,
            Value::Word(text) | Value::Quoted(text) => {
                kind != Kind::Resolution || !text.eq_ignore_ascii_case("unresolved")
            }
            _ => true,
        });

        if matches!(kind, Kind::Time | Kind::Day | Kind::Number) {
            let by = match not {
                true => Comparison::NotEqual,
                false => Comparison::Equal,
            };
            let mut parts = Vec::new();
            for value in &values {
                let with = self.point(kind, value)?;
                let field = field.clone();
                parts.push(Condition::Compare { field, by, with });
            }
            if or_empty || values.is_empty() {
                let ids = HashSet::new();
                parts.push(Condition::Has {
                    field,
                    ids,
                    or_empty,
                    not,
                });
            }
            return Ok(match not {
                true => Condition::All(parts),
                false => Condition::Any(parts),
            });
        }
        if matches!(kind, Kind::Key | Kind::ParentEpic) {
            let mut ids = HashSet::new();
            for value in &values {
                let item = self.work_item(value)?;
                ids.insert(item.id);
                if kind == Kind::ParentEpic {
                    ids.extend(
                        self.family(item)
                            .ok_or_else(|| NotLocal { part: part(value) })?,
                    );
                }
            }
            return Ok(Condition::Item { ids, not });
        }

        let mut ids = HashSet::new();
        for value in &values {
            match self.ids(&field, kind, value) {
                Some(found) => ids.extend(found),
                None => return not_local(part(value)),
            }
        }
        // These two are kept by what they follow from, so a change to that counts at once.
        let field = match kind {
            Kind::Category => "status".into(),
            Kind::Level => "issuetype".into(),
            _ => field,
        };
        Ok(Condition::Has {
            field,
            ids,
            or_empty,
            not,
        })
    }

    /// `<`, `>`, `<=` and `>=`.
    fn compare(
        &self,
        field: Arc<str>,
        kind: Kind,
        by: Comparison,
        value: &Value,
    ) -> Result<Condition, NotLocal> {
        let unknown = || NotLocal { part: part(value) };
        let has = |field: &str, ids| Condition::Has {
            field: field.into(),
            ids,
            or_empty: false,
            not: false,
        };
        Ok(match kind {
            Kind::Time | Kind::Day | Kind::Number => {
                let with = self.point(kind, value)?;
                Condition::Compare { field, by, with }
            }
            Kind::Key => {
                let (space, number) = split_key(&self.work_item(value)?.key);
                let space = space.into();
                Condition::Key { space, by, number }
            }
            Kind::Priority => {
                let list = self.known(&self.names.priorities, &field);
                let one = text(value).and_then(|text| list?.find_one(text));
                let place = self.names.priorities.by_id[&one.ok_or_else(unknown)?.id];
                // Jira lists the highest priority first.
                let all = self.names.priorities.all.iter().enumerate();
                let found = all.filter(|(at, _)| by.accepts(place.cmp(at)));
                has(&field, found.map(|(_, it)| it.id.clone()).collect())
            }
            Kind::Level => {
                let ids = self.types_at(by, value).ok_or_else(unknown)?;
                has("issuetype", ids)
            }
            _ => return not_local("<, >"),
        })
    }

    /// The list, if it has everything that work items have in this field.
    fn known<'l>(&self, list: &'l List, field: &str) -> Option<&'l List> {
        let mut used = self.index.ids_in(field);
        used.all(|id| list.by_id.contains_key(id)).then_some(list)
    }

    /// The ids that a value stands for. `None` when only Jira can tell.
    fn ids(&self, field: &str, kind: Kind, value: &Value) -> Option<Vec<Arc<str>>> {
        let names = self.names;
        let ids = |found: Vec<&Thing>| Some(found.iter().map(|it| it.id.clone()).collect());
        let which = |list: &List, wanted: &dyn Fn(&Thing) -> bool| {
            let found = list.all.iter().filter(|it| wanted(it));
            Some(found.map(|it| it.id.clone()).collect())
        };
        if let Value::Function { name, args } = value {
            let name = name.to_ascii_lowercase();
            return match (kind, &*name) {
                (Kind::Person, "currentuser") if args.is_empty() => {
                    Some(vec![names.account_id.clone()])
                }
                (
                    Kind::WorkType,
                    "standardissuetypes" | "standardworktypes" | "subtaskissuetypes"
                    | "subtaskworktypes",
                ) if args.is_empty() => {
                    let list = self.known(&names.work_types, field)?;
                    which(list, &|it| is_subtask(it) == name.starts_with("subtask"))
                }
                (Kind::Sprint, "opensprints" | "closedsprints" | "futuresprints")
                    if args.is_empty() =>
                {
                    let state = match &*name {
                        "opensprints" => "active",
                        "closedsprints" => "closed",
                        _ => "future",
                    };
                    let list = self.known(&names.sprints, field)?;
                    which(list, &|it| it.json["state"] == state)
                }
                // On custom fields Jira finds nothing, or only sometimes.
                (Kind::Version { custom: false }, "releasedversions" | "unreleasedversions") => {
                    let spaces = args.iter().map(|arg| names.spaces.find_one(arg));
                    let spaces: Vec<_> = spaces.collect::<Option<_>>()?;
                    let list = self.known(&names.versions, field)?;
                    let released = name == "releasedversions";
                    which(list, &|it| {
                        let space = &it.json["projectId"];
                        let space = space.as_u64().map(|id| id.to_string());
                        let space = space.as_deref().or(it.json["projectId"].as_str());
                        it.json["released"] == released
                            && it.json["archived"] != true
                            && (spaces.is_empty() || spaces.iter().any(|it| Some(&*it.id) == space))
                    })
                }
                _ => None,
            };
        }
        let text = text(value)?;
        match kind {
            Kind::Status => ids(self.known(&names.statuses, field)?.find(text)?),
            Kind::Category => {
                let wanted = category(text)?;
                let list = self.known(&names.statuses, "status")?;
                which(list, &|it| names.category_of(&it.id) == Some(wanted))
            }
            Kind::WorkType => ids(self.known(&names.work_types, field)?.find(text)?),
            Kind::Level => self.types_at(Comparison::Equal, value).map(Vec::from_iter),
            Kind::Priority => ids(self.known(&names.priorities, field)?.find(text)?),
            Kind::Version { .. } => ids(self.known(&names.versions, field)?.find(text)?),
            Kind::Component => ids(self.known(&names.components, field)?.find(text)?),
            Kind::Space => {
                let one = self.known(&names.spaces, field)?.find_one(text)?;
                Some(vec![one.id.clone()])
            }
            // The names of these are only here in the language of the account.
            Kind::Resolution => {
                let mut used = self.index.ids_in(field);
                Some(vec![used.find(|id| &***id == text)?.clone()])
            }
            // In quotes, Jira also looks for the number in the names.
            Kind::Sprint => {
                let id = matches!(value, Value::Word(_)).then_some(text)?;
                Some(vec![
                    self.known(&names.sprints, field)?.by_id(id)?.id.clone(),
                ])
            }
            // Labels can't be renamed, so one that nobody uses finds nothing.
            Kind::Label => {
                let text = text.to_lowercase();
                let used = self.index.ids_in(field);
                Some(
                    used.filter(|id| id.to_lowercase() == text)
                        .cloned()
                        .collect(),
                )
            }
            Kind::Person => {
                if text == &*names.account_id {
                    return Some(vec![names.account_id.clone()]);
                }
                let found = self.used(&[field, "assignee", "reporter", "creator"], text);
                match found {
                    Some(found) => (found.len() == 1).then_some(found),
                    // Someone without work items, so nothing has them.
                    None if is_account_id(text) => Some(Vec::new()),
                    None => None,
                }
            }
            // Whatever the option is, nothing has it.
            Kind::Option if self.index.ids_in(field).next().is_none() => Some(Vec::new()),
            Kind::Option => self.used(&[field], text),
            // Jira finds these by nothing else.
            Kind::Goal | Kind::AtlassianProject => {
                crate::goals::is_id(text).then(|| vec![text.into()])
            }
            Kind::Parent => {
                let item = self.work_item(value).ok()?;
                Some(vec![item.id.to_string().into()])
            }
            _ => None,
        }
    }

    /// Finds an id or a name among the work items. `None` without any, when it is the id of one
    /// and the name of another, and when the name was changed: old work items still have the
    /// old one.
    fn used(&self, fields: &[&str], text: &str) -> Option<Vec<Arc<str>>> {
        let lower = text.to_lowercase();
        let all = || fields.iter().flat_map(|field| self.index.named_in(field));
        let by_id = all().find(|it| &*it.id == text).map(|it| &it.id);
        let named = all().filter(|it| it.name.to_lowercase() == lower);
        let ids: HashSet<&Arc<str>> = named.map(|it| &it.id).chain(by_id).collect();
        let sure = match by_id {
            Some(_) => ids.len() == 1,
            None => {
                let mut names = all().filter(|it| ids.contains(&it.id));
                !ids.is_empty() && names.all(|it| it.name.to_lowercase() == lower)
            }
        };
        sure.then(|| ids.into_iter().cloned().collect())
    }

    /// The work types on this level.
    fn types_at(&self, by: Comparison, value: &Value) -> Option<HashSet<Arc<str>>> {
        let wanted: i64 = whole_number(text(value)?)?;
        let list = self.known(&self.names.work_types, "issuetype")?;
        let mut found = HashSet::new();
        for it in &list.all {
            if by.accepts(it.json["hierarchyLevel"].as_i64()?.cmp(&wanted)) {
                found.insert(it.id.clone());
            }
        }
        Some(found)
    }

    /// A work item by key or id. One that isn't here can have another key now, or isn't copied.
    fn work_item(&self, value: &Value) -> Result<&'a Facts, NotLocal> {
        let found = text(value).and_then(|text| {
            let by_key = self.index.by_key(&text.to_uppercase());
            by_key.or_else(|| {
                let id: u64 = text.parse().ok()?;
                // Jira doesn't take `010139` or `+10139` for an id.
                self.index.item(id).filter(|_| id.to_string() == text)
            })
        });
        found.ok_or_else(|| NotLocal { part: part(value) })
    }

    /// The children of an epic and their sub-tasks. `None` above the level of epics, because
    /// we haven't seen what Jira does there.
    fn family(&self, item: &Facts) -> Option<Vec<u64>> {
        let kind = self.names.work_types.by_id(&item.first("issuetype")?.id)?;
        if kind.json["hierarchyLevel"].as_i64()? > 1 {
            return None;
        }
        let children = self.index.children(item.id);
        let all = children.iter().flat_map(|child| {
            let below = self.index.children(*child).iter().copied();
            below.chain([*child])
        });
        Some(all.collect())
    }

    /// A number, time or day to compare with.
    fn point(&self, kind: Kind, value: &Value) -> Result<Point, NotLocal> {
        let point = || {
            if kind == Kind::Number {
                let text = text(value)?;
                // `parse` would also take `1e6`, `inf` and `+1`.
                let plain = text
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'.' | b'-'));
                return plain
                    .then(|| text.parse().ok())
                    .flatten()
                    .map(Point::Number);
            }
            let clock = self.clock.as_ref()?;
            let (at, timed) = match value {
                Value::Function { name, args } => (clock.function(name, args)?, false),
                value => {
                    let moment = clock.written(text(value)?)?;
                    (moment.at, moment.timed)
                }
            };
            match kind {
                Kind::Time => Some(Point::Time(at)),
                _ if timed => None,
                _ => Some(Point::Day(clock.day(at))),
            }
        };
        point().ok_or_else(|| NotLocal { part: part(value) })
    }

    /// `NOT filter = a` turns the query of the filter around, and `filter != a` its result.
    fn filters(
        &mut self,
        values: &[&Value],
        without: bool,
        not: bool,
    ) -> Result<Condition, NotLocal> {
        let turned = not && !without;
        let lent = self.lent.len();
        let mut parts = Vec::new();
        for value in values {
            let unknown = || NotLocal { part: part(value) };
            let names = self.names;
            let filter = text(value).and_then(|text| names.filters.find_one(text));
            let filter = filter.ok_or_else(unknown)?;
            self.filters += 1;
            if self.open_filters.contains(&filter.id) || self.filters > MOST_FILTERS {
                return Err(unknown());
            }
            let query = filter.json["jql"].as_str().and_then(|jql| parse(jql).ok());
            let query = query.ok_or_else(unknown)?;
            self.open_filters.push(filter.id.clone());
            parts.push(match &query.clause {
                Some(clause) => self.clause(clause, turned)?,
                None if turned => Condition::Any(Vec::new()),
                None => Condition::All(Vec::new()),
            });
            self.open_filters.pop();
            if !query.order.is_empty() && !self.lent.contains(&query.order) {
                self.lent.push(query.order);
            }
        }
        if without {
            self.lent.truncate(lent);
        }
        Ok(match (without, not) {
            (false, false) | (true, true) => Condition::Any(parts),
            (false, true) => Condition::All(parts),
            (true, false) => Condition::Without(Box::new(Condition::Any(parts))),
        })
    }

    /// A query without `ORDER BY` takes over that of its filters, if they all have the same or
    /// none.
    fn lent_order<'o>(&self, lent: &'o [Vec<Order>]) -> Result<&'o [Order], NotLocal> {
        let [first, others @ ..] = lent else {
            return Ok(&[]);
        };
        if others.is_empty() {
            return Ok(first);
        }
        // We haven't seen whether `Rank` and `rank ASC` are the same to Jira.
        let meaning = |order: &[Order]| -> Result<Vec<_>, NotLocal> {
            let each = order.iter().map(|order| {
                let (_, down) = self.sort_by(&order.field)?;
                let field = self.names.field(&order.field).map(|(id, _)| id);
                Ok((field, order.descending.unwrap_or(down)))
            });
            each.collect()
        };
        for other in others {
            if meaning(first)? != meaning(other)? {
                return Ok(&[]);
            }
        }
        not_local("ORDER BY")
    }

    /// Also tells whether it goes down when the query doesn't say.
    fn sort_by(&self, name: &str) -> Result<(SortBy, bool), NotLocal> {
        self.sorting(name)
            .ok_or_else(|| NotLocal { part: name.into() })
    }

    fn sorting(&self, name: &str) -> Option<(SortBy, bool)> {
        let names = self.names;
        let (field, kind) = names.field(name)?;
        let places = |list: &List, sign: i64| {
            let list = self.known(list, &field)?;
            let places = list.all.iter().zip(0..);
            let places = places.map(|(it, at)| (it.id.clone(), sign * at));
            Some(SortBy::Place(field.clone(), places.collect()))
        };
        Some(match (&*field, kind) {
            ("created" | "updated" | "resolutiondate" | "duedate", _) => {
                (SortBy::Value(field), true)
            }
            (_, Kind::Priority) => (places(&names.priorities, -1)?, true),
            (_, Kind::Status) => (places(&names.statuses, 1)?, true),
            (_, Kind::WorkType) => (SortBy::Place(field, self.types_by_name()?), true),
            (_, Kind::Key) => (SortBy::Key, false),
            (_, Kind::Summary) => (SortBy::Value(field), false),
            // We haven't seen how Jira sorts several people.
            ("assignee", _) => {
                let people = self.index.ids_in(&field).map(|id| (id.clone(), 0));
                let people: HashMap<_, _> = people.collect();
                if people.len() > 1 {
                    return None;
                }
                (SortBy::Place(field, people), false)
            }
            (_, Kind::Rank) => {
                let types = self.known(&names.work_types, "issuetype")?.all.iter();
                let subtask_types = types.filter(|it| is_subtask(it)).map(|it| it.id.clone());
                let subtask_types = subtask_types.collect();
                let by = SortBy::Rank {
                    field,
                    subtask_types,
                };
                (by, false)
            }
            _ => return None,
        })
    }

    /// The place of each work type by name. We haven't seen whether Jira takes the translated
    /// name, so this is `None` when that makes a difference.
    fn types_by_name(&self) -> Option<HashMap<Arc<str>, i64>> {
        let used = self.index.ids_in("issuetype");
        let used = used.map(|id| self.names.work_types.by_id(id));
        let mut used: Vec<_> = used.collect::<Option<_>>()?;
        used.sort_by_key(|it| &it.names);
        let mut places = HashMap::new();
        let mut place = 0;
        for (at, it) in used.iter().enumerate() {
            if let Some(before) = at.checked_sub(1).map(|at| used[at]) {
                let order = before.names.cmp(&it.names);
                if order != before.shown.to_lowercase().cmp(&it.shown.to_lowercase()) {
                    return None;
                }
                place += i64::from(order.is_ne());
            }
            places.insert(it.id.clone(), place);
        }
        Some(places)
    }
}

/// Functions that stand for several things.
const LISTS: [&str; 9] = [
    "openSprints",
    "closedSprints",
    "futureSprints",
    "releasedVersions",
    "unreleasedVersions",
    "standardWorkTypes",
    "subtaskWorkTypes",
    "standardIssueTypes",
    "subTaskIssueTypes",
];

fn is_subtask(work_type: &Thing) -> bool {
    work_type.json["subtask"] == true
}

fn is_done(status: &Thing) -> bool {
    status.json["statusCategory"]["key"] == "done"
}

fn work_type(it: &Thing) -> WorkType<'_> {
    WorkType {
        id: &it.id,
        name: &it.shown,
        jql_name: &it.name,
        is_subtask: is_subtask(it),
        is_epic: it.json["hierarchyLevel"] == 1,
    }
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Word(text) | Value::Quoted(text) => Some(text),
        _ => None,
    }
}

/// Such as `5b10a2844c20165700ede21a` or `70121:00000000-0000-4000-8000-000000000000`.
/// In capitals it can still be someone we know.
fn is_account_id(text: &str) -> bool {
    let plain = |text: &str, also: &str| {
        let mut chars = text.chars();
        chars.all(|c| matches!(c, '0'..='9' | 'a'..='f') || also.contains(c))
    };
    match text.split_once(':') {
        None => text.len() == 24 && plain(text, ""),
        Some((start, id)) => {
            let number = !start.is_empty() && start.bytes().all(|byte| byte.is_ascii_digit());
            number && id.len() == 36 && plain(id, "-")
        }
    }
}

/// `None` for `01` and `-0`: Jira finds nothing with those.
fn whole_number(text: &str) -> Option<i64> {
    let number: i64 = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

fn turned(op: Op, not: bool) -> Comparison {
    match (op, not) {
        (Op::Less, false) | (Op::AtLeast, true) => Comparison::Less,
        (Op::More, false) | (Op::AtMost, true) => Comparison::More,
        (Op::AtMost, false) | (Op::More, true) => Comparison::AtMost,
        _ => Comparison::AtLeast,
    }
}
