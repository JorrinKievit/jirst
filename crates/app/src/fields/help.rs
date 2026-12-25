//! What the editors know, from the local copy.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use chrono::Weekday;
use gpui_kit::{App, Entity};
use jirst_core::{
    ask::{FieldKind, FormField, Questions},
    edits::{Person, open_sprint},
    facts::Named,
    jql::Names,
    model::{RefKind, WorkItem},
    search,
};
use serde_json::Value;

use super::{Above, Help, Search};
use crate::{
    board::{
        BoardArea,
        card::{summary, work_type_of},
    },
    new_files,
    panel::rich_text::Around,
    shell::LocalCopy,
    ui::Priority,
};

/// How many parents a list has. Someone who doesn't find it in these types some more.
const PARENTS: usize = 50;

/// Where the local copy is, and who looks at it.
pub struct Known<'a> {
    pub copy: &'a LocalCopy,
    /// It has the facts of all work items.
    pub board_area: &'a Entity<BoardArea>,
    pub me: Person,
    pub questions: Option<Arc<dyn Questions>>,
}

/// Work items with the same space and work type have the same form.
#[derive(Clone)]
pub struct FormOf {
    /// The id of the space.
    pub space: String,
    pub space_key: String,
    /// The id of the work type.
    pub work_type: String,
}

impl FormOf {
    /// `None` when Jira left something out.
    pub fn of(item: &WorkItem) -> Option<FormOf> {
        let id = |field: &str| item.fields[field]["id"].as_str().map(String::from);
        Some(FormOf {
            space: id("project")?,
            space_key: item.space_key.clone(),
            work_type: id("issuetype")?,
        })
    }

    pub fn is_subtask(&self, area: &BoardArea) -> bool {
        let kind = area
            .names()
            .and_then(|names| names.work_type(&self.work_type));
        kind.is_some_and(|kind| kind.is_subtask)
    }
}

/// What an editor starts with. A work item can still say that a sprint is active when that was
/// closed, so the list of sprints decides which one is open.
pub fn value_of(item: &WorkItem, field: &FormField, names: Option<&Names>) -> Value {
    let value = &item.fields[&field.id];
    match (&field.kind, names) {
        (FieldKind::Sprint, Some(names)) if names.sprint_field() == Some(&field.id) => {
            let open = open_sprint(item, names);
            // One that someone chose isn't in a list.
            let mut all = value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice)
                .iter();
            let open = all.find(|it| open.is_some() && it["id"].as_u64() == open);
            open.cloned().unwrap_or_default()
        }
        _ => value.clone(),
    }
}

impl Help {
    /// Everything there is to choose from.
    pub fn read(known: Known, about: &FormOf, pictures: Rc<Around>, cx: &App) -> Help {
        let area = known.board_area.read(cx);
        let store = known.copy.store.borrow();
        let list = |kind| {
            let all = store.as_ref().and_then(|store| store.references(kind).ok());
            all.unwrap_or_default()
        };
        let mut people = vec![known.me];
        people.extend(area.people_in(&about.space_key));
        let mut seen = HashSet::new();
        people.retain(|it| seen.insert(it.id.clone()));
        let index = area.index();
        let named = |field: &str| -> Vec<Named> {
            let all = index.into_iter().flat_map(|index| index.named_in(field));
            let mut all: Vec<Named> = all.cloned().collect();
            all.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
            all.dedup_by(|a, b| a.id == b.id);
            all
        };
        let fields = list(RefKind::Field);
        let teams = fields
            .iter()
            .filter(|it| it.json["schema"]["type"] == "team");
        let mut versions = list(RefKind::Version);
        versions.retain(|it| it.json["projectId"].to_string().trim_matches('"') == about.space);
        let kinds = list(RefKind::WorkType);
        let levels: HashMap<String, i64> = kinds
            .iter()
            .filter_map(|it| Some((it.id.clone(), it.json["hierarchyLevel"].as_i64()?)))
            .collect();
        let names = area.names();
        let priorities = list(RefKind::Priority).into_iter().filter_map(|it| {
            let level = names?.priority_level(&it.id)?;
            Some((it.id, *Priority::ALL.get(level)?))
        });
        let work_types = kinds.iter().filter_map(|it| {
            let kind = work_type_of(&it.id, names?);
            Some((it.id.clone(), kind))
        });
        let store = store.as_ref();
        let week_start = store.and_then(|store| store.week_start().ok()?);
        Help {
            questions: known.questions,
            people,
            labels: named("labels")
                .iter()
                .map(|it| it.name.to_string())
                .collect(),
            teams: teams.flat_map(|field| named(&field.id)).collect(),
            // Jirst can't ask for them yet, so the list has only those of the work item.
            roles: Vec::new(),
            versions,
            priorities: priorities.collect(),
            work_types: work_types.collect(),
            time: store.and_then(|it| it.work_time().ok()).unwrap_or_default(),
            week_start: week_start.unwrap_or(Weekday::Mon),
            pictures,
            no_files: !new_files::may_attach(&about.space, known.copy),
            parents: parents(known.copy, known.board_area, about, levels),
            ..Help::default()
        }
    }

    /// Only what [`FieldPlace::text`](super::FieldPlace::text) needs, which is a lot faster.
    pub fn for_texts(copy: &LocalCopy) -> Help {
        let store = copy.store.borrow();
        let time = store.as_ref().and_then(|store| store.work_time().ok());
        Help {
            time: time.unwrap_or_default(),
            ..Help::default()
        }
    }
}

fn parents(
    copy: &LocalCopy,
    area: &Entity<BoardArea>,
    about: &FormOf,
    levels: HashMap<String, i64>,
) -> Search<Above> {
    let (copy, area, space) = (copy.clone(), area.clone(), about.space.clone());
    let level = levels.get(&about.work_type).copied().unwrap_or(0);
    Rc::new(move |text, cx| {
        let area = area.read(cx);
        let store = copy.store.borrow();
        let Some((index, store)) = area.index().zip(store.as_ref()) else {
            return Vec::new();
        };
        let child = (&*space, level);
        let found = search::find_parents(text, child, &levels, (index, store), PARENTS);
        let found = found.unwrap_or_default().into_iter();
        let above = found.filter_map(|id| {
            let item = index.item(id)?;
            Some(Above {
                id,
                key: item.key.to_string(),
                summary: summary(item).to_string(),
                work_type: item.first("issuetype").map_or("", |it| &it.id).into(),
            })
        });
        above.collect()
    })
}
