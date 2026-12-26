//! Making work items in the list, and putting them somewhere else.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{App, Context, Focusable, Window, prelude::*};
use jirst_core::{
    ask::FieldKind,
    edits::{Place, StatusRef},
    facts::{Fact, Facts, Index, Named},
    forms::{Form, Purpose},
    jql::Names,
    model::RefKind,
    rows::Row,
    search::shares_parents,
    store::Store,
};
use serde_json::{Map, Value, json};

use super::{
    List,
    new_row::{NewRow, NewRowEvent},
};
use crate::{
    all_work::tree::{Fits, NewAt, Tree, Where},
    board::{End, card::shown_key},
    create::{fits, last_type},
    fields::can_edit,
};

/// A work type that someone can make here.
struct Kind {
    named: Named,
    level: i64,
    /// `None` while Jirst doesn't know it.
    form: Option<Form>,
}

/// What a new work item gets from the group it is made in.
#[derive(Default)]
struct Given {
    fields: Map<String, Value>,
    status: Option<StatusRef>,
}

fn parent_of(item: &Facts) -> Option<u64> {
    item.first("parent")?.id.parse().ok()
}

/// The value of this group in the field of one of its work items, as Jira wants it for a new one.
fn value_in(field: &Value, value: &Named) -> Value {
    let is_it = |it: &Value| match it {
        Value::String(text) => **text == *value.id,
        Value::Number(id) => id.to_string() == *value.id,
        it => ["id", "accountId"].iter().any(|name| match &it[*name] {
            Value::String(id) => **id == *value.id,
            Value::Number(id) => id.to_string() == *value.id,
            _ => false,
        }),
    };
    match field {
        Value::Array(all) => all
            .iter()
            .find(|it| is_it(it))
            .map_or(Value::Null, |it| json!([it])),
        one if is_it(one) => {
            let mut one = one.clone();
            // The group is about the first choice, and the second one differs in it.
            if let Some(one) = one.as_object_mut() {
                one.remove("child");
            }
            one
        }
        _ => Value::Null,
    }
}

/// How the rows are in a list, for what dropping one means.
pub(crate) struct Order {
    pub is_nested: bool,
    pub is_grouped: bool,
}

/// Which work items get which parent, and all that move.
type Landed = (Vec<(u64, Option<u64>)>, Vec<u64>);

/// What it means when someone drops these rows there, or why it can't be.
pub(crate) fn landed(
    items: &[u64],
    (target, place, under): (u64, Where, Option<u64>),
    order: &Order,
    scope: &HashSet<u64>,
    index: &Index,
    store: &Store,
) -> Result<Landed, String> {
    let levels = store.references(RefKind::WorkType).unwrap_or_default();
    let levels = crate::edit::levels(&levels);
    // The parent that shows. One of another space doesn't.
    let shown_parent = |id: u64| {
        let parent = index.item(id).and_then(parent_of);
        parent.filter(|it| scope.contains(it))
    };
    let held: HashSet<u64> = items.iter().copied().collect();
    // What is below another one that moves comes along.
    let is_top = |id: &u64| {
        let mut above = shown_parent(*id);
        // A circle in damaged data ends too.
        for _ in 0..10 {
            match above {
                Some(it) if held.contains(&it) => return false,
                Some(it) => above = shown_parent(it),
                None => break,
            }
        }
        true
    };
    let items: Vec<u64> = items.iter().copied().filter(is_top).collect();
    let to = match place {
        Where::On => Some(target),
        _ => under,
    };
    let changes = |id: &u64| {
        let stays = place != Where::On && !order.is_nested;
        // In a group a parent can be somewhere else, so no parent above it means nothing.
        let unclear = to.is_none() && order.is_grouped;
        !stays && !unclear && shown_parent(*id) != to
    };
    let moves: Vec<u64> = items.iter().copied().filter(changes).collect();
    let mut wrong = moves.iter();
    match wrong.find_map(|id| why_not(*id, to, &levels, index, store)) {
        Some(why) => Err(why),
        None => Ok((moves.into_iter().map(|id| (id, to)).collect(), items)),
    }
}

/// Why this can't be the parent.
pub(crate) fn why_not(
    id: u64,
    to: Option<u64>,
    levels: &HashMap<String, i64>,
    index: &Index,
    store: &Store,
) -> Option<String> {
    let item = index.item(id)?;
    let kind = item.first("issuetype")?;
    let level = levels.get(&*kind.id).copied().unwrap_or_default();
    let Some(parent) = to.and_then(|id| index.item(id)) else {
        // Jira doesn't let a sub-task lose its parent.
        let key = shown_key(&item.key);
        return (level < 0).then(|| format!("{key} is a {} and needs a parent", kind.name));
    };
    let above = parent.first("issuetype")?;
    if levels.get(&*above.id).copied().unwrap_or_default() != level + 1 {
        return Some(format!(
            "A work item of type {} can't go below one of type {}",
            kind.name, above.name
        ));
    }
    let space = |it: &Facts| it.first("project").map(|it| it.id.to_string());
    let (here, there) = (space(item)?, space(parent)?);
    let shares = shares_parents(store).ok()?;
    let fits = here == there || (level >= 0 && shares(&here, &there));
    (!fits).then(|| {
        let (item, parent) = (shown_key(&item.key), shown_key(&parent.key));
        format!("{item} and {parent} are in spaces that can't share work items")
    })
}

/// The place before or after everything that is next to a row below the same parent.
pub(crate) fn end_of(rows: &[Row], item: u64, to: End) -> Option<Place> {
    // Below another heading it is about others.
    let mut parts = rows.split(|row| !matches!(row, Row::Item { .. }));
    let is_it = |row: &Row| matches!(row, Row::Item { id, .. } if *id == item);
    let rows = parts
        .find(|part| part.iter().any(is_it))?
        .iter()
        .filter_map(|row| match row {
            Row::Item { id, depth, .. } => Some((*id, *depth)),
            _ => None,
        });
    let rows: Vec<(u64, u8)> = rows.collect();
    let at = rows.iter().position(|(id, _)| *id == item)?;
    let depth = rows[at].1;
    let below = |it: &&(u64, u8)| it.1 >= depth;
    let beside = |it: &&(u64, u8)| it.1 == depth;
    Some(match to {
        End::Top => {
            let above = rows[..at].iter().rev().take_while(below);
            Place::Before(above.filter(beside).last()?.0)
        }
        End::Bottom => {
            let next = rows[at + 1..].iter().take_while(below);
            Place::After(next.filter(beside).last()?.0)
        }
    })
}

impl List {
    pub(super) fn may_create(&self, _: &App) -> bool {
        // A board can be outside every space.
        if self.only.is_some() || self.space.is_empty() {
            return false;
        }
        let store = self.copy.store.borrow();
        let may = store.as_ref().and_then(|it| it.may(&self.space).ok()?);
        may.is_none_or(|may| may.create)
    }

    pub(super) fn levels(&self) -> HashMap<String, i64> {
        let store = self.copy.store.borrow();
        let all = store
            .as_ref()
            .and_then(|it| it.references(RefKind::WorkType).ok());
        crate::edit::levels(&all.unwrap_or_default())
    }

    /// `None` while Jirst doesn't know them.
    fn kinds(&self, levels: &HashMap<String, i64>) -> Option<Vec<Kind>> {
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let types = store.create_types(&self.space).ok()??.into_iter();
        let kinds = types.map(|named| Kind {
            level: levels.get(&*named.id).copied().unwrap_or_default(),
            form: store
                .form(&self.space, &named.id, Purpose::Create)
                .ok()
                .flatten(),
            named,
        });
        Some(kinds.collect())
    }

    /// Where someone can make a work item, for the table.
    pub(super) fn ways_to_create(&self, cx: &App) -> Tree {
        let progress = self.view.time.as_ref().is_some_and(|time| time.progress);
        if !self.may_create(cx) {
            return Tree {
                progress,
                ..Tree::default()
            };
        }
        let levels = self.levels();
        let kinds = self.kinds(&levels);
        let top = self.top_level().and_then(|top| {
            let mut kinds = kinds.iter().flatten();
            let name = &kinds.find(|it| it.level == top)?.named.name;
            Some(format!("Create {}", name.to_lowercase()).into())
        });
        let ways = Tree {
            create: top,
            // Elsewhere the place of a new one isn't what someone is there for.
            between: self.time.is_some() && self.is_by_rank(),
            progress,
            ..Tree::default()
        };
        let Some(field) = &self.view.rows.group else {
            return Tree {
                creates: true,
                parents: self.parents(kinds.as_deref(), &levels),
                ..ways
            };
        };
        let groups = self.shown.iter().filter_map(|row| match row {
            Row::Group { id, value, .. } => Some((id, value.as_ref())),
            _ => None,
        });
        let kinds = kinds.unwrap_or_default();
        let groups = groups.filter(|(_, value)| {
            let mut kinds = kinds.iter().filter(|it| it.level >= 0 || field == "parent");
            kinds.any(|kind| self.fits_group(kind, field, *value, &levels, cx))
        });
        Tree {
            groups: groups.map(|(id, _)| id.clone()).collect(),
            parents: self.parents(Some(&kinds), &levels),
            ..ways
        }
    }

    /// The work types that can have a child here. Without the forms, the dialog finds out.
    fn parents(&self, kinds: Option<&[Kind]>, levels: &HashMap<String, i64>) -> HashSet<String> {
        let is_above = |level: i64| match kinds {
            Some(kinds) => kinds.iter().any(|it| it.level == level - 1),
            None => level >= 0,
        };
        let above = levels.iter().filter(|(_, level)| is_above(**level));
        above.map(|(id, _)| id.clone()).collect()
    }

    /// Whether a new work item of this type can get what the group has.
    fn fits_group(
        &self,
        kind: &Kind,
        field: &str,
        value: Option<&Named>,
        levels: &HashMap<String, i64>,
        cx: &App,
    ) -> bool {
        let Some(form) = &kind.form else { return false };
        let area = self.area.read(cx);
        let Some(value) = value else {
            // It just stays empty. A sub-task has no place without a parent.
            return kind.level >= 0;
        };
        match field {
            "issuetype" => value.id == kind.named.id,
            "status" => form.statuses.iter().any(|it| *it.id == *value.id),
            "parent" => {
                let id = value.id.parse().ok();
                let parent = area.index().and_then(|index| index.item(id?));
                let above = parent.and_then(|it| levels.get(&*it.first("issuetype")?.id));
                above == Some(&(kind.level + 1))
            }
            _ if area.names().and_then(Names::sprint_field) == Some(field) => {
                // Jira takes no work in a sprint that is over.
                let is_closed = area.names().and_then(|it| it.is_closed(&value.id));
                kind.level >= 0 && is_closed != Some(true)
            }
            _ => {
                let mut fields = form.fields.iter();
                let Some(about) = fields.find(|it| it.id == field) else {
                    return false;
                };
                // Of a time a group has only the day.
                can_edit(&about.kind, kind.level < 0)
                    && about.kind != FieldKind::DateTime
                    && match about.kind {
                        // Those have no id to look for.
                        FieldKind::Date | FieldKind::Number | FieldKind::Labels => true,
                        _ => fits(&about.kind, &json!({"id": &*value.id})),
                    }
            }
        }
    }

    /// What a work item gets that someone makes in this group.
    fn given(&self, group: &str, cx: &App) -> Given {
        let Some(field) = self.view.rows.group.as_deref() else {
            return Given::default();
        };
        let value = self.shown.iter().find_map(|row| match row {
            Row::Group { id, value, .. } if id == group => value.clone(),
            _ => None,
        });
        let Some(value) = value.filter(|_| field != "issuetype") else {
            return Given::default();
        };
        let Some(shell) = self.shell.upgrade() else {
            return Given::default();
        };
        let shell = shell.read(cx);
        if field == "parent" {
            let parent = value.id.parse().ok().and_then(|id| shell.item(id));
            let parent = parent.map(|it| ("parent".to_string(), shell.end_of(&it).shown));
            return Given {
                fields: parent.into_iter().collect(),
                status: None,
            };
        }
        // Any work item that has it knows how Jira writes it.
        let index = self.area.read(cx).index();
        let has_it = |it: &&Facts| match it.get(field) {
            Some(Fact::Items(all)) => all.iter().any(|it| it.id == value.id),
            Some(Fact::Text(text)) => *text == value.id,
            Some(Fact::Number(number)) => number.to_string() == *value.id,
            Some(Fact::Date(day)) => day.to_string() == *value.id,
            _ => false,
        };
        let item = index.and_then(|index| index.iter().find(has_it));
        let item = item.and_then(|it| shell.item(it.id));
        let found = item.map_or(Value::Null, |it| {
            match index.and_then(|index| index.item(it.id)?.get(field)) {
                // A number is written in more than one way.
                Some(Fact::Number(_)) => it.fields[field].clone(),
                _ => value_in(&it.fields[field], &value),
            }
        });
        if field == "status" {
            return Given {
                status: StatusRef::of(&found),
                ..Given::default()
            };
        }
        let mut fields = Map::new();
        if !found.is_null() {
            fields.insert(field.into(), found);
        }
        Given {
            fields,
            status: None,
        }
    }

    /// The types to choose from in a new row, and the one that was used last.
    fn types_at(&self, at: &NewAt, cx: &App) -> Option<(Vec<Named>, String)> {
        if let NewAt::Below { parent, .. }
        | NewAt::After {
            parent: Some(parent),
            ..
        } = at
        {
            let shell = self.shell.upgrade()?;
            let shell = shell.read(cx);
            return shell.types_below(&shell.item(*parent)?);
        }
        let levels = self.levels();
        let kinds = self.kinds(&levels)?.into_iter();
        let field = self.view.rows.group.as_deref();
        let value = self.shown.iter().find_map(|row| match (row, at) {
            (Row::Group { id, value, .. }, NewAt::Group(group)) if id == group => Some(value),
            _ => None,
        });
        let kinds = kinds.filter(|kind| match (field, value) {
            (Some(field), Some(value)) => {
                (kind.level >= 0 || field == "parent")
                    && self.fits_group(kind, field, value.as_ref(), &levels, cx)
            }
            _ => match self.top_level() {
                Some(top) => kind.level == top,
                None => kind.level >= 0,
            },
        });
        let types: Vec<Named> = kinds.map(|it| it.named).collect();
        let store = self.copy.store.borrow();
        let last = store
            .as_ref()
            .and_then(|it| it.setting(&last_type(&self.space)).ok()?);
        let last = last.filter(|last| types.iter().any(|it| *it.id == **last));
        let first = last.or_else(|| Some(types.first()?.id.to_string()))?;
        Some((types, first))
    }

    /// Opens a row to type a summary in, or the dialog when Jirst doesn't know the types yet.
    pub(super) fn start_new(&mut self, at: NewAt, window: &mut Window, cx: &mut Context<Self>) {
        let Some((types, last)) = self.types_at(&at, cx) else {
            return self.make(&at, None, String::new(), window, cx);
        };
        if let NewAt::Below { parent, group } = &at {
            // It is below that one, so that has to be open.
            let of = format!("{parent}/{}", group.as_deref().unwrap_or_default());
            self.view.rows.closed.retain(|it| *it != of);
        }
        let area = self.area.clone();
        let row = cx.new(|cx| NewRow::new(area, types, last, window, cx));
        let place = at.clone();
        cx.subscribe_in(
            &row,
            window,
            move |this, _, event, window, cx| match event {
                NewRowEvent::Create(kind, summary) => {
                    // It can have its real id by now.
                    let at = this.adding.as_ref().map_or(&place, |(at, _)| at).clone();
                    this.make(&at, Some(kind.clone()), summary.clone(), window, cx);
                }
                NewRowEvent::Close => {
                    this.adding = None;
                    this.show_rows(cx);
                    this.table.focus_handle(cx).focus(window, cx);
                }
            },
        )
        .detach();
        self.adding = Some((at, row));
        self.refresh(cx);
    }

    /// Makes a work item. The row stays open for the next one.
    fn make(
        &mut self,
        at: &NewAt,
        kind: Option<Named>,
        summary: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let given = match at {
            NewAt::Group(group) => self.given(group, cx),
            _ => Given::default(),
        };
        let (space, shell, at) = (self.space.clone(), self.shell.clone(), at.clone());
        let this = cx.weak_entity();
        let after = match &at {
            NewAt::After { item, .. } => Some(*item),
            _ => None,
        };
        self.wanted = true;
        // The shell reads the list again.
        window.defer(cx, move |window, cx| {
            let made = shell.update(cx, |shell, cx| match at {
                NewAt::Below { parent, .. }
                | NewAt::After {
                    parent: Some(parent),
                    ..
                } => shell.add_child(parent, kind, &summary, window, cx),
                _ => {
                    let Given { mut fields, status } = given;
                    if !summary.is_empty() {
                        fields.insert("summary".into(), json!(summary));
                    }
                    shell.make(space, kind, fields, status, window, cx)
                }
            });
            // `None` in that is one that is in the dialog now.
            let made = made.unwrap_or(None);
            if let (Some(Some(new)), Some(item)) = (made, after) {
                let place = Some((vec![new], Place::After(item)));
                let _ = shell.update(cx, |shell, cx| shell.put_rows(&[], place, cx));
            }
            let _ = this.update(cx, |this, cx| {
                // The next one comes below this one.
                if let (Some(Some(new)), Some((NewAt::After { item, .. }, _))) =
                    (made, &mut this.adding)
                {
                    *item = new;
                }
                if let Some((_, row)) = this.adding.as_ref().filter(|_| made.is_some()) {
                    row.update(cx, |row, cx| row.next(window, cx));
                }
            });
        });
    }

    pub(super) fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let (shell, text) = (self.shell.clone(), text.into());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.say(text, cx));
        });
    }

    /// Whether the place of a row says something about its rank.
    fn is_by_rank(&self) -> bool {
        self.view.rows.sort.is_none() && self.view.rows.group.is_none()
    }

    /// Gives work items another parent or another place.
    pub(super) fn dropped(
        &mut self,
        items: &[u64],
        target: u64,
        place: Where,
        under: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let order = Order {
            is_nested: self.view.rows.nested,
            is_grouped: self.view.rows.group.is_some(),
        };
        let scope: HashSet<u64> = self.scope(cx).into_iter().collect();
        let landed = {
            let store = self.copy.store.borrow();
            let (Some(index), Some(store)) = (self.area.read(cx).index(), store.as_ref()) else {
                return;
            };
            landed(items, (target, place, under), &order, &scope, index, store)
        };
        let (moves, items) = match landed {
            Ok(landed) => landed,
            Err(why) => return self.say(why, cx),
        };
        let ranks = place != Where::On && self.is_by_rank();
        if place != Where::On && !ranks {
            let why = match self.view.rows.sort.is_some() {
                true => "Sort by rank to change the order",
                false => "Remove the grouping to change the order",
            };
            self.say(why, cx);
        }
        let place = match place {
            Where::Above => Place::Before(target),
            _ => Place::After(target),
        };
        self.send(moves, ranks.then_some((items, place)), cx);
    }

    /// Changes parents and ranks, and shows the rows in their new place at once.
    fn send(
        &mut self,
        moves: Vec<(u64, Option<u64>)>,
        ranks: Option<(Vec<u64>, Place)>,
        cx: &mut Context<Self>,
    ) {
        if moves.is_empty() && ranks.is_none() {
            return;
        }
        self.wanted = true;
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.put_rows(&moves, ranks, cx));
        });
    }

    /// Tells the table which row can be the parent of the ones in the hand.
    pub(super) fn fits(&self, cx: &Context<Self>) -> Fits {
        let this = cx.weak_entity();
        Rc::new(move |items, to, cx| {
            this.upgrade().is_none_or(|this| {
                let this = this.read(cx);
                let levels = this.levels();
                let why_not = |id: &u64| this.why_not(*id, Some(to), &levels, cx);
                items.iter().all(|id| why_not(id).is_none())
            })
        })
    }

    /// Why this can't be the parent.
    pub(super) fn why_not(
        &self,
        id: u64,
        to: Option<u64>,
        levels: &HashMap<String, i64>,
        cx: &App,
    ) -> Option<String> {
        let store = self.copy.store.borrow();
        why_not(id, to, levels, self.area.read(cx).index()?, store.as_ref()?)
    }

    /// Moves a row before or after everything that is next to it below the same parent.
    pub(super) fn rank(&mut self, item: u64, to: End, cx: &mut Context<Self>) {
        if !self.is_by_rank() {
            return self.say("Sort by rank to change the order", cx);
        }
        if let Some(place) = end_of(&self.shown, item, to) {
            self.send(Vec::new(), Some((vec![item], place)), cx);
        }
    }
}
