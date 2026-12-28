//! What the table does more when its rows have children and groups: the first column with the type,
//! key and summary, opening and closing, making work items, and dragging.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, AnyView, App, Context, CursorStyle, IntoElement, Pixels, Point, Render,
    SharedString, Stateful, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        table::TableState,
        tooltip::Tooltip,
    },
    deferred, div, point,
    prelude::*,
    px, relative,
};
use jirst_core::{
    facts::Facts,
    model::{RefKind, Reference},
    rows::{self, Row, closing},
};
use serde_json::json;

use super::table::{Rows, WorkTable, WorkTableEvent, later};
use crate::{
    board::{
        End, FASTEST,
        card::{shown_key, summary, work_type_of},
        pull,
    },
    filter_bar::carried,
    shell::thousands,
    theme::{ActiveRoles, seen, unseen},
    timeline::progress,
    ui::name,
    window_tabs::opens::*,
};

pub use jirst_core::rows::WORK;
/// How much further to the right a child is.
const STEP: f32 = 20.;
/// The heading of the work items that could have a parent and have none.
const NO_PARENT: &str = "Work items without a parent";
/// The width of the column with the boxes to tick.
pub(super) const BOXES: f32 = 40.;

/// That column.
pub fn work() -> Reference {
    Reference {
        kind: RefKind::Field,
        id: WORK.into(),
        name: "Work".into(),
        json: json!({}),
    }
}

/// Where someone makes a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewAt {
    /// Below everything.
    End,
    /// The id of the group.
    Group(String),
    /// Right below a row, with the same parent.
    After {
        item: u64,
        parent: Option<u64>,
        group: Option<String>,
    },
    /// As a child. `group` is the id of the group that its parent is in.
    Below { parent: u64, group: Option<String> },
}

/// Where a row is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Above,
    Below,
    /// On it, to become its child.
    On,
}

/// One row on screen.
#[derive(Clone)]
pub(super) enum Line {
    Row {
        row: Row,
        /// The id of the group it is in.
        group: Option<Rc<str>>,
    },
    /// "+ Create", or the field that it opens, with its depth.
    New(NewAt, u8),
}

impl Line {
    /// In a table without children or groups.
    pub fn flat(id: u64) -> Line {
        let row = Row::Item {
            id,
            depth: 0,
            children: 0,
            open: true,
            muted: false,
        };
        Line::Row { row, group: None }
    }

    pub fn item(&self) -> Option<u64> {
        match self {
            Line::Row {
                row: Row::Item { id, .. },
                ..
            } => Some(*id),
            _ => None,
        }
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, now: u64) {
        match self {
            Line::Row {
                row: Row::Item { id, .. },
                ..
            }
            | Line::New(NewAt::Below { parent: id, .. }, _)
                if *id == was =>
            {
                *id = now;
            }
            Line::New(NewAt::After { item, parent, .. }, _) => {
                for id in std::iter::once(item).chain(parent).filter(|id| **id == was) {
                    *id = now;
                }
            }
            _ => {}
        }
    }

    pub fn is_muted(&self) -> bool {
        matches!(
            self,
            Line::Row {
                row: Row::Item { muted: true, .. },
                ..
            }
        )
    }

    /// Whether it is open. `None` when there is nothing below it.
    fn is_open(&self) -> Option<bool> {
        match self {
            Line::Row { row, .. } => match row {
                Row::Group { open, .. } | Row::Rest { open, .. } => Some(*open),
                Row::Item { children, open, .. } => (*children > 0).then_some(*open),
            },
            Line::New(..) => None,
        }
    }

    /// As a screen reader counts: the highest is 1.
    fn level(&self) -> usize {
        match self {
            Line::Row {
                row: Row::Item { depth, .. },
                group,
            } => usize::from(*depth) + 1 + usize::from(group.is_some()),
            Line::New(at, depth) => {
                let is_in_group = match at {
                    NewAt::End => false,
                    NewAt::Group(_) => true,
                    NewAt::Below { group, .. } | NewAt::After { group, .. } => group.is_some(),
                };
                usize::from(*depth) + 1 + usize::from(is_in_group)
            }
            _ => 1,
        }
    }

    fn depth(&self) -> u8 {
        match self {
            Line::Row {
                row: Row::Item { depth, .. },
                ..
            }
            | Line::New(_, depth) => *depth,
            _ => 0,
        }
    }
}

/// What a table with children and groups needs to know next to its rows.
#[derive(Default)]
pub struct Tree {
    /// Whether "+ Create" is below everything.
    pub creates: bool,
    /// What it says there.
    pub create: Option<SharedString>,
    /// Whether someone can make one between two rows.
    pub between: bool,
    /// Whether the status of a parent has a bar with how many of its children are done.
    pub progress: bool,
    /// The ids of the groups that have one.
    pub groups: HashSet<String>,
    /// The ids of the work types that can have a child here.
    pub parents: HashSet<String>,
    /// The field that is open.
    pub adding: Option<(NewAt, AnyView)>,
    /// The work items in the hand, and the row they are over.
    pub(crate) held: Vec<u64>,
    pub(crate) over: Option<(usize, Where)>,
    /// Whether those can go below this one. Without it, all can.
    pub fits: Option<Fits>,
    /// What `fits` said about the row they are over.
    pub(crate) is_fit: bool,
    pub(crate) is_scrolling: bool,
}

pub type Fits = Rc<dyn Fn(&[u64], u64, &App) -> bool>;

/// Where rows end up that someone drops there.
struct Landing {
    target: u64,
    place: Where,
    under: Option<u64>,
    depth: u8,
}

/// Rows in the hand.
pub(super) struct Held(Vec<u64>);

impl Rows {
    pub(super) fn id_at(&self, row: usize) -> Option<u64> {
        self.lines.get(row)?.item()
    }

    fn landing(&self, row: usize, place: Where) -> Option<Landing> {
        let line = self.lines.get(row)?;
        // Between an open row and its first child is above that child.
        let below = self.lines.get(row + 1);
        let below = below.filter(|it| place == Where::Below && it.level() > line.level());
        if let Some((below, child)) = below.and_then(|it| Some((it, it.item()?))) {
            return Some(Landing {
                target: child,
                place: Where::Above,
                under: line.item(),
                depth: below.depth(),
            });
        }
        let mut above = self.lines[..row].iter().rev();
        let above = above.find(|it| it.level() < line.level());
        Some(Landing {
            target: line.item()?,
            place,
            under: above.and_then(Line::item),
            depth: line.depth(),
        })
    }

    /// The row of a work item. In several groups, the one in this group when it is there.
    pub(super) fn row_of(&self, id: u64, group: Option<&str>) -> Option<usize> {
        let mut first = None;
        for (at, line) in self.lines.iter().enumerate() {
            let Line::Row { group: of, .. } = line else {
                continue;
            };
            if line.item() != Some(id) {
                continue;
            }
            if of.as_deref() == group {
                return Some(at);
            }
            first = first.or(Some(at));
        }
        first
    }

    pub(super) fn group_at(&self, row: usize) -> Option<Rc<str>> {
        match self.lines.get(row)? {
            Line::Row { group, .. } => group.clone(),
            Line::New(..) => None,
        }
    }

    /// What a screen reader says about a row that isn't a work item, and about the first column of
    /// one that is.
    pub(super) fn tree_words(&self, row: usize, facts: Option<&Facts>) -> Option<String> {
        let line = self.lines.get(row)?;
        let mut text = match line {
            Line::New(..) => return Some("Create".into()),
            Line::Row { row, .. } => match row {
                Row::Group { name, count, .. } => format!("{name}, {}", counted(*count)),
                Row::Rest { count, .. } => format!("{} without a parent", counted(*count)),
                Row::Item { .. } => match facts {
                    Some(facts) => {
                        let kind = facts.first("issuetype").map_or("", |it| &*it.name);
                        let place = self.place_of(facts.id);
                        let place = place.map_or(String::new(), |it| format!("{it}. "));
                        format!("{place}{kind} {} {}", shown_key(&facts.key), summary(facts))
                    }
                    None => "This work item is gone".into(),
                },
            },
        };
        match line.is_open() {
            Some(true) => text += ", open",
            Some(false) => text += ", closed",
            None => {}
        }
        if line.is_muted() {
            text += ", doesn't match the filter";
        }
        Some(text)
    }

    fn new_line(&self, at: &NewAt, depth: u8, cx: &App) -> AnyElement {
        // Its icon is right below those of the rows.
        let left = px(22. + STEP * f32::from(depth));
        if let Some((open, form)) = self.tree.as_ref().and_then(|it| it.adding.as_ref())
            && open == at
        {
            let row = h_flex().id("new-row").size_full().pl(left).pr_2().occlude();
            return row.child(form.clone()).test_support().into_any_element();
        }
        let id = match at {
            NewAt::Group(group) => format!("create-in-{group}"),
            _ => "create-row".into(),
        };
        let label = self.tree.as_ref().and_then(|it| it.create.clone());
        let label = label.filter(|_| *at == NewAt::End);
        let (table, at) = (self.table.clone(), at.clone());
        let create = Button::new(SharedString::from(id))
            .ghost()
            .small()
            .tab_stop(false)
            .accessibility_label(label.clone().unwrap_or("Create a work item here".into()))
            .child(
                h_flex()
                    .gap_1p5()
                    .text_color(cx.roles().text_muted)
                    .child(Icon::new(IconName::Plus).size_3p5())
                    .child(label.unwrap_or("Create".into())),
            )
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = table.update(cx, |_, cx| cx.emit(WorkTableEvent::Create(at.clone())));
            });
        h_flex()
            .size_full()
            .pl(left)
            .child(create)
            .into_any_element()
    }

    fn arrow(&self, row: usize, is_open: Option<bool>, cx: &App) -> AnyElement {
        let room = h_flex().flex_shrink_0().size_5().justify_center();
        let Some(is_open) = is_open else {
            return room.into_any_element();
        };
        let icon = match is_open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let table = self.table.clone();
        let what = match self.lines.get(row) {
            Some(Line::Row { row, .. }) => match row {
                Row::Group { name, .. } => name.to_string(),
                Row::Rest { .. } => NO_PARENT.into(),
                Row::Item { id, .. } => self.key_of(*id, cx),
            },
            _ => String::new(),
        };
        let act = if is_open { "Close" } else { "Open" };
        let button = Button::new(("open-row", row))
            .ghost()
            .xsmall()
            .icon(Icon::new(icon).text_color(cx.roles().text_muted))
            .tab_stop(false)
            .accessibility_label(format!("{act} {what}"))
            .aria_expanded(is_open)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                later(
                    &table,
                    move |table, _, cx| table.toggle(row, cx),
                    window,
                    cx,
                );
            });
        room.child(button).into_any_element()
    }

    /// The first column of a row.
    pub(super) fn work_cell(&self, row: usize, cx: &App) -> AnyElement {
        let Some(line) = self.lines.get(row) else {
            return div().into_any_element();
        };
        let roles = cx.roles();
        let arrow = self.arrow(row, line.is_open(), cx);
        let item = match line {
            Line::New(at, depth) => return self.new_line(at, *depth, cx),
            Line::Row { row, .. } => row,
        };
        let head = |arrow: AnyElement, title: SharedString, count: usize| {
            let count = div()
                .flex_shrink_0()
                .text_color(roles.text_muted)
                .child(thousands(count as u64));
            h_flex()
                .size_full()
                .min_w_0()
                .px_1()
                .gap_1()
                .child(arrow)
                .child(
                    div()
                        .min_w_0()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(name("group", title)),
                )
                .child(count)
        };
        let (id, depth, muted) = match item {
            Row::Group { name, count, .. } => {
                return head(arrow, name.to_string().into(), *count).into_any_element();
            }
            Row::Rest { count, .. } => {
                return head(arrow, NO_PARENT.into(), *count).into_any_element();
            }
            Row::Item {
                id, depth, muted, ..
            } => (*id, *depth, *muted),
        };
        let area = self.area.read(cx);
        let facts = area.index().and_then(|index| index.item(id));
        let line = h_flex()
            .relative()
            .size_full()
            .min_w_0()
            .pl(px(4. + STEP * f32::from(depth)))
            .pr_1()
            .gap_1p5();
        let Some(facts) = facts else {
            let gone = div().truncate().child("This work item is gone");
            return line
                .child(arrow)
                .child(gone.text_color(roles.text_muted))
                .into_any_element();
        };
        let kind = facts.first("issuetype").map(|it| it.id.clone());
        let icon = kind.as_ref().zip(area.names());
        let icon = icon.map(|(kind, names)| work_type_of(kind, names).icon(cx));
        let table = self.table.clone();
        let key = div()
            .id(("open-item", row))
            .flex_shrink_0()
            .text_color(roles.text_muted)
            .hover(|it| it.underline().text_color(roles.accent_text))
            .child(shown_key(&facts.key))
            .on_open(move |click, _, cx| {
                // With Shift it is about the row.
                let keys = click.modifiers();
                if !keys.shift || keys.secondary(cx) {
                    cx.stop_propagation();
                    let _ = table.update(cx, |_, cx| cx.emit(WorkTableEvent::Opened(id)));
                }
            })
            .test_support();
        let tree = self.tree.as_ref();
        let can_have = kind.filter(|kind| tree.is_some_and(|it| it.parents.contains(&**kind)));
        let add = can_have.map(|_| {
            let (table, group) = (self.table.clone(), self.group_at(row));
            let button = Button::new(("add-child", row))
                .xsmall()
                .icon(IconName::Plus)
                .tab_stop(false)
                .tooltip("Create child item")
                .accessibility_label(format!("Create a child item of {}", shown_key(&facts.key)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let at = NewAt::Below {
                        parent: id,
                        group: group.as_deref().map(String::from),
                    };
                    let _ = table.update(cx, |_, cx| cx.emit(WorkTableEvent::Create(at)));
                });
            // The button is see-through in dark, and the name must not show through.
            let place = div().flex_shrink_0().rounded(cx.theme().radius);
            let place = place.bg(roles.raised).child(button);
            match self.chosen {
                Some((chosen, _)) if chosen == row => place,
                // Over the end of the name, which has all of the room until then.
                _ => unseen(place.absolute().right_1()).group_hover("work-row", seen),
            }
        });
        let place = self.place_of(id).map(|place| {
            let place = div().flex_shrink_0().child(thousands(place as u64));
            place.text_xs().text_color(roles.text_muted)
        });
        line.child(arrow)
            .children(place)
            .children(icon.map(|icon| div().flex_shrink_0().child(icon)))
            .child(key)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(muted || self.is_old, |it| it.text_color(roles.text_muted))
                    .child(name("summary", summary(facts).to_string())),
            )
            .children(add)
            .into_any_element()
    }

    /// The place of a work item in the order of a plan.
    fn place_of(&self, id: u64) -> Option<usize> {
        self.marks.as_ref()?.places.get(&id).copied()
    }

    /// How many children of a work item are done, as a bar. `None` without children.
    pub(super) fn progress(&self, id: u64, cx: &App) -> Option<AnyElement> {
        self.tree.as_ref().filter(|it| it.progress)?;
        let area = self.area.read(cx);
        let (done, all) = progress(id, area.index()?, area.names()?);
        if all == 0 {
            return None;
        }
        let words = SharedString::from(format!("{done} of {all} done"));
        let label = words.clone();
        let bar = div()
            .id(("progress", id))
            .aria_label(label)
            .flex_shrink_0()
            .w(px(40.))
            .h_1()
            .rounded_full()
            .overflow_hidden()
            .bg(cx.roles().pressed)
            .child(
                div()
                    .h_full()
                    .w(relative(done as f32 / all as f32))
                    .bg(cx.roles().done),
            )
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx));
        Some(bar.test_support().into_any_element())
    }

    fn key_of(&self, id: u64, cx: &App) -> String {
        let facts = self.area.read(cx).index().and_then(|it| it.item(id));
        facts.map_or(String::new(), |it| shown_key(&it.key).to_string())
    }

    /// A "+" on the line below a row, to make one there.
    fn add_after(&self, row: usize, id: u64, cx: &App) -> Option<AnyElement> {
        let tree = self.tree.as_ref().filter(|it| it.between)?;
        let landing = self.landing(row, Where::Below)?;
        // Below an open row is its first child, and for that one there is another "+".
        if tree.adding.is_some() || landing.target != id {
            return None;
        }
        let (table, group) = (self.table.clone(), self.group_at(row));
        let (parent, key) = (landing.under, self.key_of(id, cx));
        let button = Button::new(("add-after", row))
            .xsmall()
            .icon(IconName::Plus)
            .tab_stop(false)
            .tooltip("Create below this one")
            .accessibility_label(format!("Create a work item below {key}"))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let at = NewAt::After {
                    item: id,
                    parent,
                    group: group.as_deref().map(String::from),
                };
                let _ = table.update(cx, |_, cx| cx.emit(WorkTableEvent::Create(at)));
            });
        let place = div().absolute().left(px(BOXES - 10.)).bottom(px(-10.));
        let place = unseen(place.child(button)).group_hover("work-row", seen);
        // Half of it is over the next row.
        Some(deferred(place).into_any_element())
    }

    /// Whether what is in the hand would become a child of this row.
    pub(super) fn is_target(&self, row: usize, cx: &App) -> bool {
        let tree = self.tree.as_ref().filter(|it| it.is_fit);
        let over = tree.filter(|_| cx.has_active_drag()).and_then(|it| it.over);
        over == Some((row, Where::On))
    }

    /// Lets someone pick up a row, and drop others on it or next to it.
    pub(super) fn draggable(
        &self,
        row: usize,
        line: Stateful<gpui_kit::Div>,
        cx: &mut Context<TableState<Rows>>,
    ) -> Stateful<gpui_kit::Div> {
        let (Some(tree), Some(it)) = (&self.tree, self.lines.get(row)) else {
            return line;
        };
        let line = line
            .group("work-row")
            .relative()
            .aria_level(it.level())
            .when_some(it.is_open(), |line, is_open| line.aria_expanded(is_open));
        let Some(id) = it.item() else { return line };
        let is_held = cx.has_active_drag() && tree.held.contains(&id);
        let roles = cx.roles();
        let over = tree.over.filter(|it| it.0 == row && cx.has_active_drag());
        let mark = over.map(|(_, place)| place);
        let edge = mark.filter(|it| *it != Where::On).map(|place| {
            // From the icons of the level where it ends up, so someone sees what will be above it.
            let depth = self.landing(row, place).map_or(0, |it| it.depth);
            let left = px(BOXES + 28. + STEP * f32::from(depth));
            let edge = div().absolute().left(left).right_0().h(px(2.));
            let edge = match place {
                Where::Above => edge.top(px(-1.)),
                _ => edge.bottom(px(-1.)),
            };
            deferred(edge.bg(roles.accent_text))
        });
        let ids = match self.ticked.has(id) {
            true => {
                let ticked = |id: &&u64| self.ticked.has(**id);
                self.ids.iter().filter(ticked).copied().collect()
            }
            false => vec![id],
        };
        let index = self.area.read(cx).index();
        let label: SharedString = match ids.len() {
            1 => index
                .and_then(|index| index.item(id))
                .map_or("".into(), |it| {
                    format!("{} {}", shown_key(&it.key), summary(it)).into()
                }),
            count => counted(count).into(),
        };
        let (taken, moved, dropped) = (self.table.clone(), self.table.clone(), self.table.clone());
        let picked = ids.clone();
        line.when(is_held, crate::theme::left_behind)
            .when(self.is_target(row, cx), |line| line.bg(roles.selected))
            .children(edge)
            .children(self.add_after(row, id, cx))
            .when(self.editing.is_none(), |line| {
                line.on_drag(Held(ids), move |_, at, _, cx| {
                    let _ = taken.update(cx, |table, cx| table.hold(picked.clone(), cx));
                    let name = label.clone();
                    cx.new(|_| Carried { name, at })
                })
            })
            .on_drag_move(move |event: &gpui_kit::DragMoveEvent<Held>, _, cx| {
                let (at, bounds) = (event.event.position, event.bounds);
                if !bounds.contains(&at) {
                    let _ = moved.update(cx, |table, cx| table.leave(row, cx));
                    return;
                }
                let part = f32::from(at.y - bounds.top()) / f32::from(bounds.size.height);
                let place = match part {
                    ..0.3 => Where::Above,
                    0.7.. => Where::Below,
                    _ => Where::On,
                };
                let _ = moved.update(cx, |table, cx| table.hold_over(row, place, cx));
            })
            .on_drop(move |held: &Held, window, cx| {
                let items = held.0.clone();
                let drop = move |table: &mut WorkTable, _: &mut Window, cx: &mut Context<_>| {
                    table.let_go(items, cx);
                };
                later(&dropped, drop, window, cx);
            })
    }
}

/// What moves with the pointer. Right below it, so it doesn't cover the line that shows the place.
struct Carried {
    name: SharedString,
    /// Where someone took the row.
    at: Point<Pixels>,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.at.x + px(12.))
            .pt(self.at.y + px(12.))
            .child(carried(self.name.clone(), cx))
    }
}

/// Such as "3 work items".
fn counted(count: usize) -> String {
    match count {
        1 => "1 work item".into(),
        count => format!("{} work items", thousands(count as u64)),
    }
}

impl WorkTable {
    /// Shows work items with their children and in groups. [`WorkTable::set_columns`] has to put
    /// [`work`] first.
    pub fn show_rows(&mut self, rows: rows::Rows, tree: Tree, cx: &mut Context<Self>) {
        let mut lines = Vec::with_capacity(rows.rows.len() + tree.groups.len() + 1);
        let mut group: Option<Rc<str>> = None;
        let mut is_open = false;
        let below = tree.adding.as_ref().map(|(at, _)| at.clone());
        let end = |group: &Option<Rc<str>>, is_open: bool| {
            let id = group.as_deref().filter(|_| is_open)?;
            let creates = tree.groups.contains(id);
            creates.then(|| Line::New(NewAt::Group(id.into()), 0))
        };
        for row in rows.rows {
            if let Row::Group { id, open, .. } = &row {
                lines.extend(end(&group, is_open));
                (group, is_open) = (Some(id.as_str().into()), *open);
                lines.push(Line::Row { row, group: None });
                continue;
            }
            let child = match (&row, &below) {
                (Row::Item { id, .. }, Some(NewAt::Below { parent, group: of }))
                    if id == parent && of.as_deref() == group.as_deref() =>
                {
                    below.clone()
                }
                _ => None,
            };
            let next = match (&row, &below) {
                (
                    Row::Item { id, .. },
                    Some(NewAt::After {
                        item, group: of, ..
                    }),
                ) if id == item && of.as_deref() == group.as_deref() => below.clone(),
                _ => None,
            };
            let line = Line::Row {
                row,
                group: group.clone(),
            };
            let child = child.map(|at| Line::New(at, line.depth() + 1));
            let child = child.or_else(|| Some(Line::New(next?, line.depth())));
            lines.push(line);
            lines.extend(child);
        }
        lines.extend(end(&group, is_open));
        if tree.creates {
            lines.push(Line::New(NewAt::End, 0));
        }
        self.show_lines(lines, Some(tree), cx);
    }

    /// The first row of each work item, and whether there is more below it that doesn't show.
    pub fn places(&self, cx: &App) -> HashMap<u64, (usize, bool)> {
        let mut places = HashMap::new();
        for (row, line) in self.rows(cx).lines.iter().enumerate() {
            if let Line::Row { .. } = line
                && let Some(id) = line.item()
            {
                let is_closed = line.is_open() == Some(false);
                places.entry(id).or_insert((row, is_closed));
            }
        }
        places
    }

    /// How deep a row is, and its name when it isn't a work item. `None` for one to create.
    pub fn title_at(&self, row: usize, cx: &App) -> Option<(u8, Option<String>)> {
        let line = self.rows(cx).lines.get(row)?;
        let Line::Row { row, .. } = line else {
            return None;
        };
        let depth = (line.level() - 1) as u8;
        Some(match row {
            Row::Item { .. } => (depth, None),
            Row::Group { name, count, .. } => (0, Some(format!("{name}, {}", counted(*count)))),
            Row::Rest { count, .. } => (0, Some(format!("{} without a parent", counted(*count)))),
        })
    }

    /// Opens or closes the row.
    pub(super) fn toggle(&mut self, row: usize, cx: &mut Context<Self>) {
        let line = self.rows(cx).lines.get(row).cloned();
        if let Some(Line::Row { row, group }) = &line
            && let Some(is_open) = line.as_ref().and_then(Line::is_open)
        {
            let close = closing(row, group.as_deref());
            cx.emit(WorkTableEvent::Toggled(close, !is_open));
        }
    }

    /// Right opens the row that the keyboard is at. `false` when it has something else to do.
    pub(super) fn open_with_key(&mut self, open: bool, cx: &mut Context<Self>) -> bool {
        let rows = self.rows(cx);
        let Some((row, 1)) = rows.chosen.filter(|_| rows.tree.is_some()) else {
            return false;
        };
        let depth_of = |line: &Line| match line {
            Line::New(..) => usize::MAX,
            line => line.level(),
        };
        let Some(line) = rows.lines.get(row) else {
            return false;
        };
        match line.is_open() {
            Some(is_open) if is_open != open => self.toggle(row, cx),
            _ if open => return false,
            // To what is above it.
            _ => {
                let depth = depth_of(line);
                let above = rows.lines[..row]
                    .iter()
                    .rposition(|it| depth_of(it) < depth);
                if let Some(above) = above {
                    self.go(above, 1, cx);
                }
            }
        }
        true
    }

    fn hold(&mut self, items: Vec<u64>, cx: &mut Context<Self>) {
        self.change(
            |rows| {
                if let Some(tree) = &mut rows.tree {
                    (tree.held, tree.over) = (items, None);
                }
            },
            cx,
        );
    }

    fn hold_over(&mut self, row: usize, place: Where, cx: &mut Context<Self>) {
        let is_same = |tree: &Tree| tree.over == Some((row, place));
        if self.rows(cx).tree.as_ref().is_some_and(is_same) {
            return;
        }
        let rows = self.rows(cx);
        let is_fit = rows.tree.as_ref().is_none_or(|tree| {
            let fits = tree.fits.as_ref().filter(|_| place == Where::On);
            let (Some(fits), Some(id)) = (fits, rows.id_at(row)) else {
                return true;
            };
            fits(&tree.held, id, cx)
        });
        self.change(
            |rows| {
                if let Some(tree) = &mut rows.tree {
                    tree.is_fit = is_fit;
                    // The list can be shorter than when this row was drawn.
                    let held = rows.lines.get(row).and_then(Line::item);
                    // On itself it stays where it is.
                    let is_held = held.is_some_and(|id| tree.held.contains(&id));
                    tree.over = (!is_held).then_some((row, place));
                }
            },
            cx,
        );
    }

    /// They aren't over this row any more.
    fn leave(&mut self, row: usize, cx: &mut Context<Self>) {
        let over = self.rows(cx).tree.as_ref().and_then(|it| it.over);
        if over.is_some_and(|it| it.0 == row) {
            self.change(
                |rows| {
                    if let Some(tree) = &mut rows.tree {
                        tree.over = None;
                    }
                },
                cx,
            );
        }
    }

    fn let_go(&mut self, items: Vec<u64>, cx: &mut Context<Self>) {
        let over = self.change(
            |rows| {
                let tree = rows.tree.as_mut()?;
                tree.held.clear();
                tree.over.take()
            },
            cx,
        );
        let landing = over.and_then(|(row, place)| self.rows(cx).landing(row, place));
        if let Some(Landing {
            target,
            place,
            under,
            ..
        }) = landing.filter(|it| !items.contains(&it.target))
        {
            cx.emit(WorkTableEvent::Dropped {
                items,
                target,
                place,
                under,
            });
        }
    }

    /// Whether a work item can have a child that someone makes here.
    pub fn can_create_below(&self, id: u64, cx: &App) -> bool {
        let rows = self.rows(cx);
        let facts = rows.area.read(cx).index().and_then(|it| it.item(id));
        let kind = facts.and_then(|it| it.first("issuetype"));
        let tree = rows
            .tree
            .as_ref()
            .filter(|_| rows.row_of(id, None).is_some());
        tree.zip(kind)
            .is_some_and(|(tree, kind)| tree.parents.contains(&*kind.id))
    }

    /// Opens the field for a child of a work item.
    pub fn create_below(&mut self, id: u64, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let chosen = rows.chosen.and_then(|(row, _)| rows.group_at(row));
        let row = rows.row_of(id, chosen.as_deref());
        let group = row.and_then(|row| rows.group_at(row));
        cx.emit(WorkTableEvent::Create(NewAt::Below {
            parent: id,
            group: group.as_deref().map(String::from),
        }));
    }

    /// Moves the row that the keyboard is at to one end.
    pub fn rank(&mut self, to: End, cx: &mut Context<Self>) {
        if let Some(id) = self.current(cx).filter(|_| self.rows(cx).tree.is_some()) {
            cx.emit(WorkTableEvent::Ranked(id, to));
        }
    }

    /// Scrolls while a row is held near the top or bottom, as the board does.
    pub(super) fn follow_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_held = |tree: &Tree| !tree.held.is_empty();
        if !cx.has_active_drag() || !self.rows(cx).tree.as_ref().is_some_and(is_held) {
            return;
        }
        if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
            cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        }
        let handle = self.state.read(cx).vertical_scroll_handle.clone();
        let scroll = handle.0.borrow().base_handle.clone();
        let (at, view) = (window.mouse_position(), scroll.bounds());
        let pull = match view.contains(&at) {
            true => pull(at.y, view.top(), view.bottom()),
            false => 0.,
        };
        let is_busy = self
            .rows(cx)
            .tree
            .as_ref()
            .is_some_and(|it| it.is_scrolling);
        let was = scroll.offset();
        let to = |by: Pixels| (was.y - by).clamp(-scroll.max_offset().y, px(0.));
        if is_busy || to(px(pull)) == was.y {
            return;
        }
        let set = |table: &mut Self, on: bool, cx: &mut Context<Self>| {
            let act = |rows: &mut Rows| {
                if let Some(tree) = &mut rows.tree {
                    tree.is_scrolling = on;
                }
            };
            table.change(act, cx);
        };
        set(self, true, cx);
        let y = to(px(pull * FASTEST / 60.));
        cx.on_next_frame(window, move |this, _, cx| {
            scroll.set_offset(point(was.x, y));
            set(this, false, cx);
            cx.notify();
        });
    }
}
