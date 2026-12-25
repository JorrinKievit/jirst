//! The filters of a board as one list of fields, whatever way each of them is kept.

use std::sync::Arc;

use super::{Board, BoardSettings, Filters, title};
use crate::{
    facts::{Facts, Index},
    jql::Names,
    query::{
        Choice, FieldFilter, Found, Test,
        basic::{CURRENT_USER, Reader},
        options,
    },
};

/// Whether a sub-task counts for what its parent has in this field.
pub(super) fn is_of_parent(field: &str, names: &Names) -> bool {
    field == "parent" || Some(field) == names.sprint_field()
}

/// The field of [`Filters::sprints`], which is only for boards with sprints.
fn sprints<'n>(settings: &BoardSettings, names: &'n Names) -> Option<&'n str> {
    let field = names.sprint_field();
    field.filter(|_| settings.kind.has_sprints())
}

fn active(settings: &BoardSettings) -> Vec<u64> {
    settings.active_sprints().map(|it| it.id).collect()
}

impl Filters {
    /// Every field that is filtered on.
    pub fn fields(
        &self,
        settings: &BoardSettings,
        index: &Index,
        names: &Names,
    ) -> Vec<FieldFilter> {
        self.fields_with(&active(settings), settings, index, names)
    }

    /// The same, with the sprints that count.
    pub(crate) fn fields_with(
        &self,
        open: &[u64],
        settings: &BoardSettings,
        index: &Index,
        names: &Names,
    ) -> Vec<FieldFilter> {
        let mut all = Vec::new();
        let mut add = |field: &str, choices: Vec<Option<Choice>>| {
            if !choices.is_empty() {
                let (field, test) = (field.into(), Test::Any(choices));
                all.push(FieldFilter { field, test });
            }
        };
        let reader = Reader { names, index };
        let named = |field: &str, ids: Vec<Option<Arc<str>>>| {
            let kind = names.kind_of(field);
            let choices = kind.map(|kind| reader.named(field, kind, &ids));
            choices.unwrap_or_default()
        };
        let ids = |all: &[Option<String>]| -> Vec<Option<Arc<str>>> {
            all.iter().map(|id| Some(id.as_deref()?.into())).collect()
        };
        add("assignee", named("assignee", ids(&self.assignees)));
        let mut parents = named("parent", ids(&self.parents));
        for parent in parents.iter_mut().flatten() {
            name_parent(parent, index);
        }
        add("parent", parents);
        add("labels", named("labels", ids(&self.labels)));
        let work_types = self.work_types.iter().map(|name| {
            let same = names.work_types().filter(|it| it.name == name);
            Some(Choice {
                name: name.clone(),
                ids: same.map(|it| it.id.into()).collect(),
            })
        });
        add("issuetype", work_types.collect());
        if let Some(field) = sprints(settings, names) {
            let chosen = open.iter().filter(|id| self.sprints.contains(id));
            let chosen = chosen.map(|id| Some(id.to_string().into()));
            add(field, named(field, chosen.collect()));
        }
        all.extend(self.more.iter().cloned());
        all
    }

    /// Changes the filter on one field. An empty test takes it away.
    pub fn set(&mut self, filter: FieldFilter, settings: &BoardSettings, names: &Names) {
        let FieldFilter { field, test } = filter;
        let sprints = sprints(settings, names) == Some(&*field);
        match &*field {
            "assignee" => self.assignees.clear(),
            "parent" => self.parents.clear(),
            "labels" => self.labels.clear(),
            "issuetype" => self.work_types.clear(),
            _ if sprints => self.sprints.clear(),
            _ => {}
        }
        self.more.retain(|it| it.field != field);
        if test.is_empty() {
            return;
        }
        let Test::Any(choices) = &test else {
            return self.more.push(FieldFilter { field, test });
        };
        let ids = || {
            let ids = choices.iter().flat_map(|choice| match choice {
                None => vec![None],
                Some(choice) => choice.ids.iter().cloned().map(Some).collect(),
            });
            ids.collect::<Vec<_>>()
        };
        match &*field {
            "assignee" => {
                let me = |id: String| match &*id {
                    CURRENT_USER => names.account_id().to_string(),
                    _ => id,
                };
                self.assignees = ids().into_iter().map(|id| id.map(me)).collect();
            }
            "parent" => self.parents = ids(),
            "labels" => self.labels = ids(),
            "issuetype" => {
                let names = choices.iter().flatten().map(|it| it.name.clone());
                self.work_types = names.collect();
            }
            _ if sprints => {
                let ids = ids().into_iter().flatten();
                self.sprints = ids.filter_map(|id| id.parse().ok()).collect();
            }
            _ => self.more.push(FieldFilter { field, test }),
        }
    }
}

fn name_parent(parent: &mut Choice, index: &Index) {
    if let Some(id) = parent.ids.first() {
        let id = super::Ref {
            id,
            name: &parent.name,
        };
        parent.name = title(id, index).into();
    }
}

impl Board {
    /// What there is to choose from in a field: what some card has, and what is chosen.
    pub fn options_for(
        &self,
        field: &str,
        chosen: Option<&Test>,
        settings: &BoardSettings,
        index: &Index,
        names: &Names,
    ) -> Vec<Found> {
        options_for(
            &self.items,
            &active(settings),
            field,
            chosen,
            settings,
            index,
            names,
        )
    }
}

/// The same for the work items of a board or its backlog, with the sprints that count there.
pub(crate) fn options_for(
    items: &[u64],
    open: &[u64],
    field: &str,
    chosen: Option<&Test>,
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
) -> Vec<Found> {
    let of_parent = is_of_parent(field, names);
    let about = |item| match of_parent {
        true => holder(item, index, names),
        false => item,
    };
    let items = items.iter().filter_map(|id| index.item(*id));
    let mut all = options(field, items.map(about), chosen, names, index);
    if field == "parent" {
        for parent in all.iter_mut().filter_map(|it| it.choice.as_mut()) {
            name_parent(parent, index);
        }
        all.sort_by_cached_key(|it| {
            let name = it.choice.as_ref().map(|it| it.name.to_lowercase());
            (name.is_none(), name)
        });
    }
    if sprints(settings, names) == Some(field) {
        // Every work item is in one of these or in none. The others are those it was in before.
        let open: Vec<String> = open.iter().map(u64::to_string).collect();
        all.retain(|it| {
            let choice = it.choice.as_ref();
            choice.is_some_and(|it| it.ids.iter().any(|id| open.contains(id)))
        });
    }
    all
}

/// The work item that says which sprint and epic this one is in.
fn holder<'a>(item: &'a Facts, index: &'a Index, names: &Names) -> &'a Facts {
    let kind = item
        .first("issuetype")
        .and_then(|it| names.work_type(&it.id));
    let above = kind.filter(|it| it.is_subtask).and_then(|_| item.parent());
    above.and_then(|id| index.item(id)).unwrap_or(item)
}
