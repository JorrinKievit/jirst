//! The steps of a plan: changes that only the plan shows, until someone saves them.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{
    Change, Edit, EditError, NewItem, Person, Step, apply,
    create::{self, item_in},
    fields, is_hidden, is_new, links, new_key,
    stored::{blank, me, value_in, with_edits},
};
use crate::{
    model::WorkItem,
    rank,
    store::{Store, StoreError, read_work_time, subtasks_of, work_item_in_jira},
};

/// The value that a change started from, the one of now and the new one.
#[derive(Default)]
pub(crate) struct Values {
    /// The same as `now`, unless it became something else since.
    pub was: Value,
    pub now: Value,
    pub wanted: Value,
}

impl Change {
    /// Whether a plan can hold it.
    pub(crate) fn fits_a_plan(&self) -> bool {
        matches!(
            self,
            Change::Create(_)
                | Change::Status { .. }
                | Change::Assignee { .. }
                | Change::Field { .. }
                | Change::Items { .. }
                | Change::Estimate { .. }
                | Change::Rank { .. }
                | Change::Link { .. }
                | Change::Unlink { .. }
        )
    }

    /// The parent that a work item gets with it. `None` when it isn't about that.
    pub(crate) fn parent(&self) -> Option<Option<u64>> {
        match self {
            Change::Create(new) => Some(new.parent()),
            Change::Field { field, to, .. } if field == "parent" => Some(item_in(to)),
            _ => None,
        }
    }

    fn does_nothing(&self) -> bool {
        match self {
            Change::Items { add, remove, .. } => add.is_empty() && remove.is_empty(),
            _ => self
                .values()
                .is_some_and(|(from, to)| self.is_same(&from, &to) && !self.does_more()),
        }
    }
}

impl NewItem {
    /// Without the parent that it would be made with.
    pub(crate) fn leave_parent(&mut self) {
        self.fields.remove("parent");
    }

    pub(crate) fn above(&self) -> Option<u64> {
        self.parent()
    }

    pub(crate) fn title(&self) -> &str {
        self.summary()
    }
}

/// A list with a change of it.
fn changed_list(old: &Value, add: &[Value], remove: &[Value]) -> Value {
    let mut all = json!({"list": old});
    fields::put_items(&mut all, "list", add, remove);
    all["list"].take()
}

impl Step {
    /// `None` when nothing changes.
    fn tidy(self) -> Option<Step> {
        let step = self.usual();
        (!step.does_nothing()).then_some(step)
    }

    /// There is one way to say who does it.
    pub(crate) fn usual(mut self) -> Step {
        if let Change::Field {
            field, from, to, ..
        } = &self.change
            && field == "assignee"
        {
            self.change = Change::Assignee {
                from: Person::of(from),
                to: Person::of(to),
            };
        }
        self
    }

    pub(crate) fn does_nothing(&self) -> bool {
        self.change.does_nothing()
    }

    /// What it changes, as two of the same thing. `None` for a place, which can go by an older one.
    pub(crate) fn about(&self) -> Option<impl Eq + std::hash::Hash + use<>> {
        let is_rank = matches!(self.change, Change::Rank { .. });
        (!is_rank).then(|| self.change.subject(self.item, 0))
    }

    /// Whether both change the same thing, such as one field of a work item or one link.
    pub(crate) fn is_about(&self, other: &Step) -> bool {
        match (&self.change, &other.change) {
            (Change::Rank { .. }, Change::Rank { .. }) => self.item == other.item,
            (a, b) => a.subject(self.item, 0) == b.subject(other.item, 0),
        }
    }

    /// Takes in a later change of the same thing. Nothing can be left of it, as when it goes back
    /// to the first value.
    pub(crate) fn then(mut self, later: Change) -> Option<Step> {
        let is_link = |change: &Change| matches!(change, Change::Link { .. });
        if self.change.link().is_some() {
            return (is_link(&self.change) == is_link(&later)).then_some(self);
        }
        self.change = match (self.change, later) {
            (
                Change::Items {
                    field,
                    name,
                    mut add,
                    mut remove,
                },
                Change::Items {
                    add: then_add,
                    remove: then_remove,
                    ..
                },
            ) => {
                // Someone only removes what is there, so taking that back leaves nothing.
                let before = json!(then_add);
                let then = (&*then_add, &*then_remove);
                fields::merge((&mut add, &mut remove), then, &before);
                Change::Items {
                    field,
                    name,
                    add,
                    remove,
                }
            }
            (
                Change::Items { add, remove, .. },
                Change::Field {
                    mut from,
                    to,
                    field,
                    name,
                },
            ) => {
                from = changed_list(&from, &remove, &add);
                Change::Field {
                    field,
                    name,
                    from,
                    to,
                }
            }
            (
                Change::Field {
                    field,
                    name,
                    from,
                    to,
                },
                Change::Items { add, remove, .. },
            ) => Change::Field {
                field,
                name,
                from,
                to: changed_list(&to, &add, &remove),
            },
            (first, mut later) => {
                if let Some((from, _)) = first.values() {
                    later.set_from(&from);
                }
                later
            }
        };
        self.tidy()
    }

    /// The value before it is another one now. `None` when nothing is left to do.
    pub(crate) fn from(mut self, value: &Value) -> Option<Step> {
        self.change.set_from(value);
        self.tidy()
    }

    fn as_edit(&self, at: usize, key: String, summary: String, now: DateTime<Utc>) -> Edit {
        let mut edit = blank(self.item, key, summary, self.change.clone(), now);
        // A link gets an id from this, which has to differ from those of pending edits.
        edit.id = -(at as i64) - 1;
        edit
    }
}

/// How the work items look that these steps are about, on top of their pending edits. That is also
/// the other end of a link, and the sub-tasks that follow the sprint of their parent. `last` is the
/// field of the ranks and the last one.
pub(crate) fn with_steps(
    store: &Store,
    steps: &[Step],
    mut last: Option<(&str, Option<String>)>,
    now: DateTime<Utc>,
) -> Result<HashMap<u64, WorkItem>, StoreError> {
    // Everything from the same moment, as in `Store::work_item`.
    let db = store.db.unchecked_transaction()?;
    let mut items = HashMap::new();
    let mut subtasks: HashMap<u64, Vec<u64>> = HashMap::new();
    for step in steps {
        let Change::Create(new) = &step.change else {
            continue;
        };
        let edit = step.as_edit(0, new_key(step.item), new.summary().into(), now);
        let mut item = create::row(&db, &edit)?;
        if let Some((field, last)) = &mut last {
            let rank = rank::between(last.as_deref(), None);
            item.fields[*field] = json!(rank);
            *last = Some(rank);
        }
        if let Some(parent) = fields::parent_of_subtask(&item) {
            subtasks.entry(parent).or_default().push(step.item);
        }
        items.insert(step.item, item);
    }
    for id in steps.iter().map(|step| step.item) {
        read(&db, id, &mut items)?;
    }
    let mut about: HashMap<u64, Vec<Edit>> = HashMap::new();
    for (at, step) in steps.iter().enumerate() {
        let Some(item) = items.get(&step.item) else {
            continue;
        };
        if matches!(step.change, Change::Create(_)) {
            continue;
        }
        let summary = item.fields["summary"].as_str().unwrap_or_default();
        let edit = step.as_edit(at, item.key.clone(), summary.into(), now);
        let other = step.change.link().map(|(_, _, other)| other.id);
        about.entry(step.item).or_default().push(edit.clone());
        if let Some(other) = other {
            read(&db, other, &mut items)?;
            about.entry(other).or_default().push(edit);
        } else if step.change.is_sprint() {
            let mut below = subtasks_of(&db, step.item)?;
            below.extend(subtasks.get(&step.item).into_iter().flatten());
            for id in below {
                read(&db, id, &mut items)?;
                let edit = Edit {
                    item: id,
                    ..edit.clone()
                };
                about.entry(id).or_default().push(edit);
            }
        }
    }
    let (me, time) = (me(&db)?, read_work_time(&db)?);
    for (id, mut edits) in about {
        let Some(item) = items.get_mut(&id) else {
            continue;
        };
        for edit in &mut edits {
            // The link can have got its real id since.
            links::find_again(&item.fields, id, edit.item, &mut edit.change);
        }
        apply(&db, item, &edits, &me, &time)?;
    }
    Ok(items)
}

/// Reads a work item as [`seen_now`], unless it is there already or gone.
fn read(db: &Connection, id: u64, items: &mut HashMap<u64, WorkItem>) -> Result<(), StoreError> {
    if !items.contains_key(&id)
        && let Some(item) = seen_now(db, id)?
    {
        items.insert(id, item);
    }
    Ok(())
}

/// A work item with its pending edits. `None` when it's gone, archived or waits to be deleted.
pub(crate) fn seen_now(db: &Connection, id: u64) -> Result<Option<WorkItem>, StoreError> {
    let item = work_item_in_jira(db, id)?;
    let item = item.map(|item| with_edits(db, item)).transpose()?;
    Ok(item.filter(|item| !is_hidden(item)))
}

/// `item` is as people see it outside the plan. `None` when it's new in the plan, so nobody else
/// can have changed it.
pub(crate) fn values_of(
    db: &Connection,
    step: &Step,
    item: Option<&WorkItem>,
) -> Result<Values, StoreError> {
    let change = &step.change;
    if let Some((_, _, other)) = change.link() {
        let is_there = item.is_some_and(|item| links::is_there(&item.fields, step.item, change));
        let shown = |is_there: bool| match is_there {
            true => other.shown.clone(),
            false => Value::Null,
        };
        let is_new = matches!(change, Change::Link { .. });
        return Ok(Values {
            was: shown(!is_new),
            now: shown(is_there || item.is_none() && !is_new),
            wanted: shown(is_new),
        });
    }
    let now = item.map(|item| value_in(db, item, change)).transpose()?;
    let now = now.flatten();
    Ok(match change {
        Change::Create(new) => Values {
            wanted: json!({"name": new.summary()}),
            ..Values::default()
        },
        Change::Rank { shown, .. } => Values {
            wanted: json!(shown),
            ..Values::default()
        },
        Change::Items { add, remove, .. } => {
            let now = now.unwrap_or_default();
            Values {
                was: now.clone(),
                wanted: changed_list(&now, add, remove),
                now,
            }
        }
        _ => {
            let (from, wanted) = change.values().unwrap_or_default();
            let from = fields::only_open(db, &from)?;
            let now = match item {
                Some(_) => now.unwrap_or_default(),
                None => from.clone(),
            };
            let was = match change.is_same(&from, &now) {
                true => now.clone(),
                false => from,
            };
            Values { was, now, wanted }
        }
    })
}

/// A step the way it can be saved now: it starts from the value of now. `None` when there is
/// nothing left to do.
pub(crate) fn to_save(db: &Connection, mut step: Step) -> Result<Option<Step>, EditError> {
    if is_new(step.item) && work_item_in_jira(db, step.item)?.is_none() {
        // It has no links yet, so there is nothing to remove.
        let is_unlink = matches!(step.change, Change::Unlink { .. });
        return Ok((!is_unlink).then_some(step));
    }
    let Some(item) = seen_now(db, step.item)? else {
        return Err(EditError::Gone);
    };
    if matches!(step.change, Change::Unlink { .. }) {
        let is_there = links::is_there(&item.fields, step.item, &step.change);
        links::find_again(&item.fields, step.item, step.item, &mut step.change);
        return Ok(is_there.then_some(step));
    }
    if step.change.values().is_none() {
        return Ok(Some(step));
    }
    let values = values_of(db, &step, Some(&item))?;
    if let Change::Status {
        transition, form, ..
    } = &mut step.change
        && values.was != values.now
    {
        // Those were for a move from another status, so sync finds the way again.
        (*transition, *form) = (String::new(), None);
    }
    Ok(step.from(&values.now))
}
