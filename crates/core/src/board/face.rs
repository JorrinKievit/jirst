//! What a card shows next to its summary, key and people.

use std::{collections::HashMap, fmt, sync::Arc};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{BoardKind, BoardSettings, BoardView, CardColour, CardField, Column, days_in_column};
use crate::{
    adf,
    agents::{self, Session},
    details::{LEFT_OUT_TYPES, Shown, is_time, type_of},
    development::{Development, FIELD_TYPE},
    duration,
    edits::Person,
    facts::{Fact, Facts, Index, Named},
    jql::Names,
};

/// How many fields someone can add to the cards of a board.
pub const MOST_FIELDS: usize = 3;
/// How many fields every card looks at.
const FIRST: usize = 6;

/// These have a place of their own on a card, see [`CardField`], or they hold what only Jira reads.
const NOT_CHOSEN: [&str; 7] = [
    "assignee",
    "issuetype",
    "parent",
    "priority",
    "statusCategory",
    "summary",
    "workratio",
];

/// What someone put at the top of a card. Jira's own covers can't be read, so it is only theirs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cover {
    Colour(CardColour),
    /// The id of an attachment of the work item.
    Picture {
        attachment: String,
    },
}

/// Only what is turned on, and what there is.
#[derive(Clone, Default, PartialEq)]
pub struct Face {
    /// Name and value, in the order in which someone chose them.
    pub fields: Vec<(Arc<str>, Shown)>,
    pub estimate: Option<Arc<str>>,
    /// Whole days in this column. `None` too while Jirst doesn't know them.
    pub days: Option<u16>,
    /// How many linked work items it has.
    pub links: u16,
    pub flagged: bool,
    pub cover: Option<Cover>,
    pub development: Option<Development>,
    /// What an agent does here, when that is something to know.
    pub agent: Option<Session>,
    /// What every card has, but not these.
    pub hidden: Arc<[CardField]>,
}

impl Face {
    pub fn shows(&self, field: CardField) -> bool {
        !self.hidden.contains(&field)
    }
}

/// Without the values, so Jira content can't end up in a log.
impl fmt::Debug for Face {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Face({} fields)", self.fields.len())
    }
}

/// A field that someone wants to see.
struct Chosen<'a> {
    id: &'a str,
    name: Arc<str>,
    /// What it holds, such as `user`.
    kind: &'a str,
    is_list: bool,
    is_link: bool,
}

/// The fields that someone can add to the cards of a board, by name: those that at least one of
/// these work items has a value for.
pub fn fields_to_show(
    items: impl Iterator<Item = u64>,
    index: &Index,
    names: &Names,
) -> Vec<Named> {
    // Every id is there once, so its address says which one it is. A board has a lot of them.
    let mut seen: HashMap<*const u8, &Arc<str>> = HashMap::new();
    for item in items.filter_map(|id| index.item(id)) {
        for (field, fact) in item.fields() {
            let is_empty =
                matches!(fact, Fact::Long(text) | Fact::Text(text) if text.trim().is_empty());
            if !is_empty {
                seen.entry(field.as_ptr()).or_insert(field);
            }
        }
    }
    let can_show = |id: &&Arc<str>| {
        let schema = names.field_schema(id);
        !schema.is_null()
            && !NOT_CHOSEN.contains(&&***id)
            && !LEFT_OUT_TYPES.contains(&type_of(schema))
            && names.flag_field() != Some(&***id)
    };
    let ids = seen.into_values().filter(can_show);
    let mut all: Vec<Named> = ids
        .map(|id| Named {
            id: id.clone(),
            name: names.field_name(id).into(),
        })
        .collect();
    all.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
    all
}

/// The field with the estimate that this board counts.
pub(crate) fn estimate_field<'a>(settings: &'a BoardSettings, names: &'a Names) -> Option<&'a str> {
    // A team-managed board doesn't tell, and its spaces all have the same field.
    let of_team = || match settings.kind {
        BoardKind::Team { .. } => names.field_of_type("jsw-story-points"),
        _ => None,
    };
    settings.estimate.as_deref().or_else(of_team)
}

/// Gives the face of every card of one board.
pub(crate) struct Faces<'a> {
    index: &'a Index,
    names: &'a Names,
    now: DateTime<Utc>,
    columns: &'a [Column],
    fields: Vec<Chosen<'a>>,
    estimate: Option<&'a str>,
    /// When it was created, the estimate, the flag, development, and then the chosen ones.
    wanted: [Option<&'a Arc<str>>; FIRST + MOST_FIELDS],
    days: bool,
    links: bool,
    covers: bool,
    hidden: Arc<[CardField]>,
}

impl<'a> Faces<'a> {
    pub fn new(
        settings: &'a BoardSettings,
        view: &'a BoardView,
        index: &'a Index,
        names: &'a Names,
        now: DateTime<Utc>,
    ) -> Faces<'a> {
        let chosen: Vec<_> = view
            .fields
            .iter()
            .take(MOST_FIELDS)
            .map(|id| {
                let schema = names.field_schema(id);
                let is_list = schema["type"] == "array";
                let kind = if is_list { "items" } else { "type" };
                Chosen {
                    id,
                    name: names.field_name(id).into(),
                    kind: schema[kind].as_str().unwrap_or_default(),
                    is_list,
                    is_link: type_of(schema) == "url",
                }
            })
            .collect();
        let estimate = estimate_field(settings, names).filter(|_| view.estimate);
        let development = names.field_of_type(FIELD_TYPE).filter(|_| view.development);
        let first = [
            Some("created"),
            Some("status"),
            estimate,
            names.flag_field(),
            development,
            names.sessions_field(),
        ];
        let mut wanted = [None; FIRST + MOST_FIELDS];
        let all = first.into_iter().chain(chosen.iter().map(|it| Some(it.id)));
        for (wanted, id) in wanted.iter_mut().zip(all) {
            *wanted = id.and_then(|id| index.shared(id));
        }
        Faces {
            index,
            names,
            now,
            columns: &settings.columns,
            fields: chosen,
            estimate,
            wanted,
            days: view.days.unwrap_or(!settings.kind.has_sprints()),
            links: view.links,
            covers: view.covers,
            hidden: view.hidden.as_slice().into(),
        }
    }

    /// `column` is the place of its column. Without one, it has no days.
    pub fn of(&self, item: &Facts, column: Option<usize>) -> Face {
        let [
            created,
            status,
            estimate,
            flag,
            development,
            sessions,
            chosen @ ..,
        ] = item.look_up(&self.wanted);
        let chosen = self.fields.iter().zip(chosen);
        let chosen = chosen
            .filter_map(|(field, fact)| Some((field.name.clone(), self.shown(fact?, field)?)));
        let column = column.filter(|_| self.days).map(|at| &self.columns[at]);
        let days = column.and_then(|column| {
            let Some(Fact::Time(created)) = created else {
                return None;
            };
            let changes = self.index.status_changes(item.id)?;
            Some(days_in_column(*created, changes, column, self.now))
        });
        Face {
            fields: chosen.collect(),
            estimate: self.estimate.and_then(|field| match estimate? {
                Fact::Number(number) => Some(self.number(field, *number).into()),
                _ => None,
            }),
            days,
            links: match self.links {
                true => item.links().len().try_into().unwrap_or(u16::MAX),
                false => 0,
            },
            flagged: matches!(flag, Some(Fact::Items(_))),
            cover: (self.covers)
                .then(|| self.index.cover(item.id).cloned())
                .flatten(),
            development: match development {
                Some(Fact::Development(development)) => Some(*development),
                _ => None,
            },
            agent: match sessions {
                Some(Fact::Agents(all)) => {
                    let status = match status {
                        Some(Fact::Items(items)) => items.first(),
                        _ => None,
                    };
                    let is_done = status.is_some_and(|it| self.names.is_done(&it.id));
                    agents::current(all, is_done, self.now).cloned()
                }
                _ => None,
            },
            hidden: self.hidden.clone(),
        }
    }

    fn number(&self, field: &str, number: f64) -> String {
        match is_time(field) {
            true => duration::write(number as i64, &self.names.work_time()),
            false => number.to_string(),
        }
    }

    /// In a form that fits on a card. `None` when there is nothing to say.
    fn shown(&self, fact: &Fact, field: &Chosen) -> Option<Shown> {
        let person = |named: &Named| Person {
            id: named.id.to_string(),
            name: named.name.to_string(),
            email: None,
        };
        Some(match fact {
            Fact::Text(text) if text.trim().is_empty() => return None,
            Fact::Text(text) if field.is_link && adf::is_safe_link(text) => {
                Shown::Link(text.to_string())
            }
            Fact::Text(text) => Shown::Text(text.to_string()),
            Fact::Long(start) if start.is_empty() => return None,
            Fact::Long(start) => Shown::Text(start.to_string()),
            Fact::Number(number) if is_time(field.id) => {
                Shown::Text(self.number(field.id, *number))
            }
            Fact::Number(number) => Shown::Number(*number),
            Fact::Time(time) => Shown::Time(*time),
            // What someone typed can look like a date.
            Fact::Date(date) if field.kind == "string" => Shown::Text(date.to_string()),
            Fact::Date(date) => Shown::Date(*date),
            Fact::Development(_) | Fact::Agents(_) => return None,
            Fact::Items(items) => match (items.as_ref(), field.kind) {
                ([one], "user") if !field.is_list => Shown::Person(person(one)),
                (all, "user") => Shown::People(all.iter().map(person).collect()),
                ([parent], _) if field.id == "parent" => {
                    let id = parent.id.parse().ok();
                    let above = id.and_then(|id| self.index.item(id));
                    match above.and_then(|above| above.get("summary")) {
                        Some(Fact::Text(summary)) => Shown::WorkItem {
                            key: parent.name.to_string(),
                            summary: summary.to_string(),
                        },
                        _ => Shown::Text(parent.name.to_string()),
                    }
                }
                ([one], _) if !field.is_list => Shown::Text(one.name.to_string()),
                (all, _) => Shown::Tags(all.iter().map(|it| it.name.to_string()).collect()),
            },
        })
    }
}
