//! Any list of work items, counted by what is in a field.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::Lookup;
use crate::{
    facts::Index,
    jql::{Entry, Kind, Names, write},
    model::Reference,
    query::{
        Basic, Choice, FieldFilter, Test,
        basic::{filterable, told_apart},
    },
};

/// How many values a chart shows. The rest is "Other" there.
const MOST: usize = 20;

/// The work items with the same value.
#[derive(Clone, PartialEq)]
pub struct Slice {
    /// `None` for the ones that have nothing in this field.
    pub value: Option<Choice>,
    pub items: Vec<u64>,
    /// Finds these, together with the query that the report is about.
    pub jql: String,
}

impl Slice {
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// From 0 to 1, of this many work items.
    pub fn share(&self, of: usize) -> f64 {
        super::average(self.count() as f64, of)
    }
}

/// The biggest first, and the work items without a value last. One with three labels is in three
/// of them. Leaves out the ones that aren't in the local copy.
pub fn by_field(items: &[u64], field: &str, about: &Lookup) -> Vec<Slice> {
    let kind = about.names.kind_of(field);
    let entries = kind.map_or(vec![], |kind| about.names.entries(kind));
    let listed: HashMap<&str, usize> = entries
        .iter()
        .zip(0..)
        .map(|(it, at)| (it.id, at))
        .collect();
    let mut named: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for entry in &entries {
        named.entry(entry.name).or_default().push(entry);
    }
    // Every team-managed space has its own "Done".
    let is_one = matches!(kind, Some(Kind::Status | Kind::WorkType | Kind::Priority));

    let mut slices: Vec<Slice> = Vec::new();
    let mut known: HashMap<Arc<str>, usize> = HashMap::new();
    // By what makes two values the same slice.
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut without = Vec::new();
    for item in about.items(items) {
        let values = item.items(field);
        if values.is_empty() {
            without.push(item.id);
        }
        for value in values {
            let at = *known.entry(value.id.clone()).or_insert_with(|| {
                let entry = listed.get(&*value.id).map(|at| &entries[*at]);
                let same = entry.and_then(|entry| named.get(entry.name));
                let same = same.map_or(&[][..], Vec::as_slice);
                let choice = match entry {
                    Some(entry) if same.len() > 1 && !is_one => Choice {
                        name: told_apart(entry, &entries),
                        ids: vec![value.id.to_string()],
                    },
                    Some(entry) => Choice {
                        name: entry.name.into(),
                        ids: same.iter().map(|it| it.id.to_string()).collect(),
                    },
                    None => Choice {
                        name: value.name.to_string(),
                        ids: vec![value.id.to_string()],
                    },
                };
                let key = match kind {
                    // To Jira, a label in capitals is the same one.
                    Some(Kind::Label) => choice.name.to_lowercase(),
                    _ => choice.ids[0].clone(),
                };
                *places.entry(key).or_insert_with(|| {
                    slices.push(slice(field, Some(choice)));
                    slices.len() - 1
                })
            });
            if slices[at].items.last() != Some(&item.id) {
                slices[at].items.push(item.id);
            }
        }
    }
    slices.sort_by_cached_key(|it| {
        let name = it.value.as_ref().map(|value| value.name.to_lowercase());
        (std::cmp::Reverse(it.count()), name)
    });
    if !without.is_empty() {
        let mut none = slice(field, None);
        none.items = without;
        slices.push(none);
    }
    slices
}

fn slice(field: &str, value: Option<Choice>) -> Slice {
    let fields = vec![FieldFilter {
        field: field.into(),
        test: Test::Any(vec![value.clone()]),
    }];
    let query = Basic {
        fields,
        ..Basic::default()
    }
    .to_query();
    Slice {
        value,
        items: Vec::new(),
        jql: write(&query),
    }
}

/// What a chart draws of [`by_field`], and what it calls "Other". A table shows all of them.
pub fn on_chart(slices: &[Slice]) -> (Vec<&Slice>, Vec<&Slice>) {
    let (values, none): (Vec<_>, Vec<_>) = slices.iter().partition(|it| it.value.is_some());
    let (shown, other) = values.split_at(values.len().min(MOST));
    (shown.iter().copied().chain(none).collect(), other.to_vec())
}

/// Two fields against each other.
#[derive(PartialEq)]
pub struct Grid {
    /// Their counts are the totals of the columns.
    pub xs: Vec<Slice>,
    /// The same for the rows.
    pub ys: Vec<Slice>,
    /// Per row, a number per column.
    pub cells: Vec<Vec<usize>>,
    /// Each work item once, so it can be less than the totals together.
    pub total: usize,
}

impl Grid {
    /// Finds what is in one cell, as in [`Slice::jql`].
    pub fn jql(&self, x: usize, y: usize) -> String {
        format!("{} AND {}", self.xs[x].jql, self.ys[y].jql)
    }
}

pub fn by_two(items: &[u64], x: &str, y: &str, about: &Lookup) -> Grid {
    let (xs, ys) = (by_field(items, x, about), by_field(items, y, about));
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    for (at, slice) in xs.iter().enumerate() {
        for item in &slice.items {
            places.entry(*item).or_default().push(at);
        }
    }
    let row = |slice: &Slice| {
        let mut row = vec![0; xs.len()];
        for at in slice
            .items
            .iter()
            .filter_map(|item| places.get(item))
            .flatten()
        {
            row[*at] += 1;
        }
        row
    };
    Grid {
        cells: ys.iter().map(row).collect(),
        total: about
            .items(items)
            .map(|it| it.id)
            .collect::<HashSet<_>>()
            .len(),
        xs,
        ys,
    }
}

/// The fields worth counting by: the ones with choices, people or the like that some work item has.
pub fn countable(names: &Names, index: &Index) -> Vec<Reference> {
    let mut fields = filterable(&names.fields());
    fields.retain(|field| {
        let is_used = index.named_in(&field.id).next().is_some();
        is_used && can_count(names, &field.id)
    });
    fields
}

/// Whether a field has values that work items can share.
pub(crate) fn can_count(names: &Names, field: &str) -> bool {
    matches!(
        names.kind_of(field),
        Some(
            Kind::Status
                | Kind::WorkType
                | Kind::Priority
                | Kind::Resolution
                | Kind::Space
                | Kind::Person
                | Kind::Version { .. }
                | Kind::Component
                | Kind::Label
                | Kind::Option
                | Kind::Sprint
                | Kind::Goal
                | Kind::AtlassianProject
        )
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::reports::made::{CHOICE, DATE, Made, PERSON, SPRINT};

    fn site() -> Made {
        let person = |id: &str| json!({"accountId": id, "displayName": id.to_uppercase()});
        Made::new(&[
            (
                "1@12-01T09",
                json!({"labels": ["b", "a", "say \"hi\""], "assignee": person("kim"),
                    "reporter": person("sam"), "creator": person("sam"),
                    "fixVersions": [{"id": "70", "name": "1.0"}],
                    SPRINT: [{"id": 20, "name": "Sprint 20"}, {"id": 21, "name": "Sprint 21"}],
                    CHOICE: {"id": "900", "value": "Red"}, PERSON: person("kim")}),
            ),
            (
                "2@12-01T09",
                json!({"labels": ["A", "a"], "assignee": person("kim"),
                    "fixVersions": [{"id": "71", "name": "1.0"}],
                    "components": [{"id": "50", "name": "Quotes"}],
                    CHOICE: {"id": "901", "value": "Blue"}}),
            ),
            (
                "5@12-01T09",
                json!({"project": {"id": "2", "key": "CD", "name": "CD"},
                    "priority": {"id": "3", "name": "High"},
                    SPRINT: [{"id": 21, "name": "Sprint 21"}]}),
            ),
            (
                "3@12-01T09",
                json!({"assignee": person("alex"), DATE: "2026-12-24"}),
            ),
        ])
    }

    fn show(slices: &[Slice]) -> String {
        let each = slices.iter().map(|it| {
            let name = it.value.as_ref().map_or("None", |value| &value.name);
            format!("{name}:{}", it.count())
        });
        each.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn count_by_field() {
        let made = site();
        let count = |field: &str| show(&by_field(&made.items, field, &made.lookup()));
        for (field, expected) in [
            // By the name of now, and one "Done" for two spaces.
            ("status", "Done:2 Doing:1 To Do:1"),
            ("assignee", "KIM:2 ALEX:1 None:1"),
            ("priority", "High:1 None:3"),
            ("issuetype", "Story:4"),
            // Capitals don't matter.
            ("labels", "a:2 b:1 say \"hi\":1 None:2"),
            ("components", "Quotes:1 None:3"),
            ("fixVersions", "1.0 (AB):1 1.0 (CD):1 None:2"),
            (SPRINT, "Sprint 21:2 Sprint 20:1 None:2"),
            ("reporter", "SAM:1 None:3"),
            ("creator", "SAM:1 None:3"),
            ("resolution", "Fixed:1 None:3"),
            ("project", "AB:3 CD:1"),
            (CHOICE, "Blue:1 Red:1 None:2"),
            (PERSON, "KIM:1 None:3"),
        ] {
            assert_eq!(count(field), expected, "{field}");
        }
        let labels = by_field(&made.items, "labels", &made.lookup());
        assert_eq!(labels[0].share(made.items.len()), 0.5);
        assert_eq!(
            show(&by_field(&[1, 99], "status", &made.lookup())),
            "To Do:1"
        );
        assert!(by_field(&[], "status", &made.lookup()).is_empty());

        let fields = countable(&made.names, &made.index);
        let mut fields: Vec<&str> = fields.iter().map(|it| &*it.id).collect();
        fields.sort();
        let mut expected = vec![
            "status",
            "assignee",
            "priority",
            "issuetype",
            "labels",
            "components",
            "fixVersions",
            SPRINT,
            "reporter",
            "creator",
            "resolution",
            "project",
            CHOICE,
            PERSON,
        ];
        expected.sort();
        assert_eq!(fields, expected);
    }

    #[test]
    fn many_values() {
        let label = |at: usize| ("1@12-01T09", json!({"labels": [format!("l{at:02}")]}));
        let items: Vec<(&str, Value)> = (0..23).map(label).collect();
        let mut made = Made::new(&items);
        let all = by_field(&made.items, "labels", &made.lookup());
        let (shown, other) = on_chart(&all);
        assert_eq!((all.len(), shown.len(), other.len()), (23, 20, 3));
        made.items.truncate(20);
        let all = by_field(&made.items, "labels", &made.lookup());
        assert!(on_chart(&all).1.is_empty());
        // "None" is always there.
        let none = by_field(&[1], "assignee", &made.lookup());
        assert_eq!(on_chart(&none).0.len(), 1);
    }

    #[test]
    fn jql_of_a_slice() {
        let made = site();
        for field in countable(&made.names, &made.index) {
            for slice in by_field(&made.items, &field.id, &made.lookup()) {
                assert_eq!(made.find(&slice.jql), slice.items, "{}", slice.jql);
            }
        }
    }

    #[test]
    fn two_fields() {
        let made = site();
        let grid = by_two(&made.items, "labels", "assignee", &made.lookup());
        assert_eq!(show(&grid.xs), "a:2 b:1 say \"hi\":1 None:2");
        assert_eq!(show(&grid.ys), "KIM:2 ALEX:1 None:1");
        assert_eq!(grid.cells, [[2, 1, 1, 0], [0, 0, 0, 1], [0, 0, 0, 1]]);
        // The first has three labels.
        assert_eq!(grid.total, 4);
        for (y, row) in grid.cells.iter().enumerate() {
            for (x, count) in row.iter().enumerate() {
                assert_eq!(made.find(&grid.jql(x, y)).len(), *count);
            }
        }
    }
}
