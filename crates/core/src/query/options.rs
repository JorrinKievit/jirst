//! Which fields there are to filter on, and what there is to choose from in each.

use std::{collections::HashMap, sync::Arc};

use super::basic::{self, Choice, Reader, Test, is_filterable, is_one_for_all, is_text};
use crate::{
    agents,
    details::{LEFT_OUT_TYPES, is_time, type_of},
    development,
    facts::{self, Fact, Facts, Index},
    jql::{Entry, Kind, Names},
    model::RefKind,
};

/// How someone says what a field has to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Choices,
    /// Choices too.
    People,
    Text,
    /// Only Jira can look for words in it, because the facts have at most its start.
    LongText,
    Dates,
    /// Dates too, for something that always has one.
    Period,
    Numbers,
}

/// A field to filter on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterOn {
    pub id: String,
    pub name: String,
    pub control: Control,
}

/// Something to choose, and how many work items have it. `None` is an empty field.
pub struct Found {
    pub choice: Option<Choice>,
    pub count: usize,
}

impl Names {
    /// Every field that [`basic::filterable`] gives, by name.
    pub fn filter_fields(&self) -> Vec<FilterOn> {
        let all = self
            .known_fields()
            .filter(|(id, _, json)| is_filterable(id, json));
        let mut all: Vec<_> = all.map(|it| self.describe(it.0, Some(it))).collect();
        all.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
        all
    }

    /// The fields that can be a column, by their id and name. Also those that nobody can filter on.
    pub fn column_fields(&self) -> Vec<(String, String)> {
        let all = self.known_fields().filter(|(id, _, json)| {
            let kind = type_of(&json["schema"]);
            // Jira's own list has the comments too, whatever it says here.
            let shows = json["navigable"] != false || *id == "comment";
            let is_ours = [development::FIELD_TYPE, agents::FIELD_TYPE].contains(&kind);
            shows && (is_ours || !LEFT_OUT_TYPES.contains(&kind))
        });
        all.map(|(id, name, _)| (id.into(), name.into())).collect()
    }

    /// The fields whose values work items can be grouped by. Nearly every text is different.
    pub fn group_fields(&self) -> Vec<(String, String)> {
        let all = self.known_fields().filter(|(id, _, json)| {
            let schema = &json["schema"];
            let is_list = match schema["type"].as_str() {
                Some("array") => matches!(schema["items"].as_str(), Some("user" | "group")),
                Some(kind) => matches!(
                    kind,
                    "user" | "group" | "team" | "option-with-child" | "securitylevel"
                ),
                None => false,
            };
            is_list || is_time(id) || (is_filterable(id, json) && !is_text(id, json))
        });
        all.map(|(id, name, _)| (id.into(), name.into())).collect()
    }

    /// Whether Jirst knows enough of what is in a field to sort by it.
    pub fn can_sort(&self, id: &str) -> bool {
        let Some((_, _, json)) = self.known_fields().find(|(it, ..)| *it == id) else {
            return false;
        };
        let schema = &json["schema"];
        if facts::LEFT_OUT.contains(&id) || self.filter_on(id).control == Control::LongText {
            return false;
        }
        let known = |kind: &str| {
            matches!(
                kind,
                "date" | "datetime" | "group" | "number" | "option" | "option-with-child"
            ) || matches!(
                kind,
                "securitylevel" | "string" | "team" | "user" | "version"
            )
        };
        self.kind_of(id).is_some()
            || match schema["type"].as_str() {
                Some("array") => schema["items"].as_str().is_some_and(known),
                kind => kind.is_some_and(known),
            }
    }

    /// Also for a field that is gone, because someone can still have a filter on it.
    pub fn filter_on(&self, id: &str) -> FilterOn {
        self.describe(id, self.known_fields().find(|(it, ..)| *it == id))
    }

    fn describe(&self, id: &str, field: Option<(&str, &str, &serde_json::Value)>) -> FilterOn {
        let is_text = field.is_some_and(|(_, _, json)| is_text(id, json));
        let is_short = field.is_some_and(|(_, _, json)| {
            let custom = json["schema"]["custom"].as_str().unwrap_or_default();
            id == "summary" || custom.ends_with(":textfield")
        });
        FilterOn {
            id: id.into(),
            name: match field {
                // Not every site has it in its list.
                None if id == "statusCategory" => "Status category".into(),
                field => field.map_or(id, |(_, name, _)| name).into(),
            },
            control: match self.kind_of(id) {
                _ if is_short => Control::Text,
                _ if is_text => Control::LongText,
                Some(Kind::Person) => Control::People,
                Some(Kind::Time | Kind::Day) => Control::Dates,
                Some(Kind::Number) => Control::Numbers,
                _ => Control::Choices,
            },
        }
    }
}

/// What these work items have in a field, and what `test` has chosen, because otherwise nobody
/// could take that away. An empty field is last.
pub fn options<'i>(
    field: &str,
    items: impl Iterator<Item = &'i Facts>,
    test: Option<&Test>,
    names: &Names,
    index: &Index,
) -> Vec<Found> {
    // Any kind that has no list will do for the others.
    let kind = names.kind_of(field).unwrap_or(Kind::Option);
    let stored = match kind {
        Kind::Category => "status",
        _ => field,
    };
    let mut counts: HashMap<Option<&str>, usize> = HashMap::new();
    let mut shown: HashMap<&str, &str> = HashMap::new();
    for item in items {
        match item.get(stored) {
            None => *counts.entry(None).or_default() += 1,
            Some(Fact::Items(all)) => {
                for it in all.iter() {
                    let id = match kind {
                        Kind::Category => names.category_of(&it.id),
                        _ => Some(&*it.id),
                    };
                    let Some(id) = id else { continue };
                    *counts.entry(Some(id)).or_default() += 1;
                    shown.insert(id, &it.name);
                }
            }
            Some(_) => {}
        }
    }
    let entries = names.entries(kind);
    let used: Vec<&str> = entries
        .iter()
        .filter(|it| counts.contains_key(&Some(it.id)))
        .map(|it| it.name)
        .collect();
    let mut ids: Vec<Option<Arc<str>>> = Vec::new();
    for it in &entries {
        // One that stands for all of them has all of their ids.
        let is_used = match is_one_for_all(kind) {
            true => used.contains(&it.name),
            false => counts.contains_key(&Some(it.id)),
        };
        if is_used {
            ids.push(Some(it.id.into()));
        }
    }
    let mut rest: Vec<&str> = counts.keys().flatten().copied().collect();
    rest.retain(|id| !entries.iter().any(|it| it.id == *id));
    rest.sort_unstable();
    ids.extend(rest.into_iter().map(|id| Some(id.into())));

    let reader = Reader { names, index };
    let choices = reader.named(field, kind, &ids).into_iter().flatten();
    let mut all: Vec<Found> = choices
        .map(|mut choice| {
            let count = |id: &String| counts.get(&Some(&**id)).copied().unwrap_or_default();
            // What these work items call it, when there is no list that says it.
            if let [id] = &*choice.ids
                && choice.name == *id
                && let Some(name) = shown.get(&**id)
            {
                choice.name = name.to_string();
            }
            Found {
                count: choice.ids.iter().map(count).sum(),
                choice: Some(choice),
            }
        })
        .collect();
    let mut empty = counts.get(&None).copied();
    if let Some(Test::Any(chosen) | Test::NoneOf(chosen)) = test {
        for one in chosen {
            let Some(one) = one else {
                empty.get_or_insert(0);
                continue;
            };
            if !all.iter().flat_map(|it| &it.choice).any(|it| it.is(one)) {
                let choice = Some(one.clone());
                all.push(Found { choice, count: 0 });
            }
        }
    }
    // These have an order of their own.
    let is_in_order = matches!(
        kind,
        Kind::Status | Kind::Category | Kind::Priority | Kind::Version { .. }
    );
    if !is_in_order {
        let name = |it: &Found| it.choice.as_ref().map(|it| it.name.to_lowercase());
        all.sort_by_cached_key(name);
    }
    all.extend(empty.map(|count| Found {
        choice: None,
        count,
    }));
    all
}

/// What work items of a space can have in a field that has a list on this site, in the order of that
/// list. Also what none of them has now.
pub fn possible(field: &str, space: &str, names: &Names, index: &Index) -> Vec<Choice> {
    let Some(kind) = names.kind_of(field) else {
        return Vec::new();
    };
    let key = names.thing(RefKind::Space, space);
    let key = key.and_then(|(_, json)| json["key"].as_str());
    // A space like that has its own, and none of the others.
    let has_own = names.is_team_managed(space) && matches!(kind, Kind::Status | Kind::WorkType);
    let entries = names.entries(kind);
    let is_here = |it: &&Entry| match it.space {
        Some(_) => it.space == key,
        None => !has_own && kind != Kind::Sprint,
    };
    let here: Vec<&Entry> = entries.iter().filter(is_here).collect();
    let is_same = |it: &&Entry| {
        here.iter()
            .any(|one| one.id == it.id || is_one_for_all(kind) && one.name == it.name)
    };
    let ids = entries.iter().filter(is_same).map(|it| Some(it.id.into()));
    let ids: Vec<Option<Arc<str>>> = ids.collect();
    let all = Reader { names, index }.named(field, kind, &ids);
    all.into_iter().flatten().collect()
}

impl basic::Choice {
    /// Whether it is about the same thing. The ids of a status can change, when a new space has
    /// one with the same name.
    pub fn is(&self, other: &Choice) -> bool {
        match self.ids.is_empty() {
            true => self.name == other.name,
            false => self.ids.iter().any(|id| other.ids.contains(id)),
        }
    }
}
