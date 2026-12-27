//! Entries in columns, one for each tag of a field.

use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, Bounds, Context, IntoElement, KeyDownEvent, Pixels, Render, Role, ScrollHandle,
    ScrollStrategy, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::wiki::databases::{Entry, Field, Kind, Layout, Tag, Value};

use super::{DatabaseView, cards::measures};
use crate::{
    releases::row_after,
    shortcuts::LIST,
    theme::{ActiveRoles, lifted_shadow},
    ui::{ColumnHeader, column, name, stay_in_view},
    wiki::database::entry::can_write,
};

/// A tag, and the places of the entries that have it in what shows.
pub struct Column {
    /// `None` for the entries without one.
    pub tag: Option<Tag>,
    pub entries: Vec<usize>,
}

pub struct Lists {
    pub cards: VirtualListScrollHandle,
    pub columns: Vec<Column>,
    /// How high the card of each entry is that shows.
    pub heights: Vec<f32>,
    /// Where the entry is that the keyboard is at.
    pub cursor_at: Rc<Cell<Bounds<Pixels>>>,
    /// By the id of the tag. Empty for the entries without one.
    scrolls: HashMap<String, VirtualListScrollHandle>,
    across: ScrollHandle,
}

impl Default for Lists {
    fn default() -> Self {
        Lists {
            cards: VirtualListScrollHandle::new(),
            columns: Vec::new(),
            heights: Vec::new(),
            cursor_at: Rc::default(),
            scrolls: HashMap::new(),
            across: ScrollHandle::new(),
        }
    }
}

/// A card in the hand.
#[derive(Clone)]
struct Held {
    entry: String,
    from: Option<String>,
    title: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(240.))
            .px_2p5()
            .py_1p5()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .child(name("held", self.title.clone()))
    }
}

fn id_of(tag: Option<&Tag>) -> String {
    tag.map(|it| it.id.clone()).unwrap_or_default()
}

impl DatabaseView {
    /// The field that this layout is about: the chosen one, or else the first that can be it.
    pub(super) fn group_field(&self, kind: &Kind) -> Option<Arc<Field>> {
        let fields = &self.database.fields;
        let on = self.view.group.as_ref();
        let chosen = fields.iter().find(|it| Some(&it.id) == on.map(|on| &on.id));
        let chosen = chosen.filter(|it| it.kind == *kind);
        let first = || fields.iter().find(|it| it.kind == *kind);
        chosen.or_else(first).cloned()
    }

    pub(super) fn sort_in_columns(&self) -> Vec<Column> {
        let Some(field) = self.group_field(&Kind::Tags) else {
            return Vec::new();
        };
        let mut columns: Vec<Column> = field
            .options
            .iter()
            .map(|it| Column {
                tag: Some(it.clone()),
                entries: Vec::new(),
            })
            .collect();
        let mut places: HashMap<String, usize> = HashMap::new();
        for (at, it) in columns.iter().enumerate() {
            places.insert(id_of(it.tag.as_ref()), at);
        }
        let mut without = Vec::new();
        for (at, entry) in self.data.shown.entries.iter().enumerate() {
            match entry.value(&field.id) {
                Value::Tags(tags) => {
                    for tag in tags {
                        // One that someone took out of the field can still be on an entry.
                        let place = *places.entry(tag.id.clone()).or_insert_with(|| {
                            columns.push(Column {
                                tag: Some(tag.clone()),
                                entries: Vec::new(),
                            });
                            columns.len() - 1
                        });
                        columns[place].entries.push(at);
                    }
                }
                _ => without.push(at),
            }
        }
        columns.insert(
            0,
            Column {
                tag: None,
                entries: without,
            },
        );
        columns
    }

    fn may_move(&self) -> bool {
        self.view.layout == Layout::Board && self.may.is_ok() && can_write(&Kind::Tags)
    }

    /// The columns that an entry can go to: their name, the tag that it loses and the one it gets.
    pub(super) fn moves_of(
        &self,
        entry: &Entry,
    ) -> Vec<(SharedString, Option<String>, Option<Tag>)> {
        let field = self.group_field(&Kind::Tags).filter(|_| self.may_move());
        let Some(field) = field else {
            return Vec::new();
        };
        let tags = match entry.value(&field.id) {
            Value::Tags(tags) => &tags[..],
            _ => &[],
        };
        // The menu is on the card in one of its columns.
        let here = self.lists.columns.get(self.cursor_column);
        let here = here.and_then(|it| it.tag.as_ref());
        let from = here.filter(|it| tags.contains(it)).or(tags.first());
        let from = from.map(|it| it.id.clone());
        let others = self.lists.columns.iter().filter(|it| match &it.tag {
            Some(tag) => !tags.contains(tag),
            None => !tags.is_empty(),
        });
        let others = others.map(|it| {
            let label = it.tag.as_ref().map(|it| it.label.clone().into());
            let label = label.unwrap_or_else(|| self.name_without(&field));
            (label, from.clone(), it.tag.clone())
        });
        others.collect()
    }

    fn name_without(&self, field: &Field) -> SharedString {
        format!("No {}", field.name).into()
    }

    /// Takes one tag away and gives another. `None` as the new one takes all of them away.
    pub(super) fn move_card(
        &mut self,
        id: &str,
        from: Option<&str>,
        to: Option<&Tag>,
        cx: &mut Context<Self>,
    ) {
        let id = &*self.id_now(id);
        let field = self.group_field(&Kind::Tags);
        let Some((field, entry)) = field.zip(self.data.entry(id).cloned()) else {
            return;
        };
        let saw = entry.value(&field.id).clone();
        if let Some(why) = self.why_not(&field, &saw) {
            return self.say(why.to_string(), cx);
        }
        let mut tags = match &saw {
            Value::Tags(tags) => tags.clone(),
            _ => Vec::new(),
        };
        match to {
            None => {
                // Also those of other columns, which nobody dragged it out of.
                if tags.len() > 1 {
                    let names: Vec<_> = tags.iter().map(|it| &*it.label).collect();
                    let title = self.data.title(&entry);
                    self.say(format!("Took {} away from {title}", names.join(", ")), cx);
                }
                tags.clear();
            }
            Some(to) => {
                let at = tags.iter().position(|it| Some(&*it.id) == from);
                tags.retain(|it| Some(&*it.id) != from && it.id != to.id);
                tags.insert(at.unwrap_or(tags.len()).min(tags.len()), to.clone());
            }
        }
        let new = match tags.is_empty() {
            true => Value::Empty,
            false => Value::Tags(tags),
        };
        if new == saw {
            return;
        }
        self.cursor = Some(id.into());
        let columns = &self.lists.columns;
        let place = columns.iter().position(|it| it.tag.as_ref() == to);
        self.cursor_column = place.unwrap_or_default();
        self.change(id, &field, saw, new, cx);
    }

    fn on_board_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_on_entry(event, window, cx) {
            return cx.stop_propagation();
        }
        let columns = &self.lists.columns;
        let Some(column) = columns.get(self.cursor_column) else {
            return;
        };
        let at = |it: &usize| self.data.shown.entries[*it].id.clone();
        let now = column
            .entries
            .iter()
            .position(|it| Some(at(it)) == self.cursor);
        let now = now.unwrap_or_default();
        let has_any = |it: &usize| !columns[*it].entries.is_empty();
        let (column, row) = match &*event.keystroke.key {
            _ if event.keystroke.modifiers.modified() => return,
            // Over empty columns.
            "left" => match (0..self.cursor_column).rev().find(has_any) {
                Some(column) => (column, now),
                None => (self.cursor_column, now),
            },
            "right" => match (self.cursor_column + 1..columns.len()).find(has_any) {
                Some(column) => (column, now),
                None => (self.cursor_column, now),
            },
            _ => match row_after(now, column.entries.len(), event) {
                Some(row) => (self.cursor_column, row),
                None => return,
            },
        };
        let entries = &columns[column].entries;
        let row = row.min(entries.len().saturating_sub(1));
        self.cursor = entries.get(row).map(at);
        self.cursor_column = column;
        let id = id_of(columns[column].tag.as_ref());
        if let Some(scroll) = self.lists.scrolls.get(&id) {
            scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.lists.across.scroll_to_item(column);
        self.focus.focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn draw_board(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(field) = self.group_field(&Kind::Tags) else {
            return self.no_field(
                "A board needs a field with tags, and this database has none.",
                cx,
            );
        };
        for it in &self.lists.columns {
            let scrolls = &mut self.lists.scrolls;
            let scroll = scrolls.entry(id_of(it.tag.as_ref()));
            scroll.or_insert_with(VirtualListScrollHandle::new);
        }
        // Always one card that Tab goes to.
        let shown = &self.data.shown.entries;
        let is_there = |column: &Column| {
            let mut ids = column.entries.iter().map(|it| &shown[*it].id);
            ids.any(|it| Some(it) == self.cursor.as_ref())
        };
        let columns = &self.lists.columns;
        if !columns.get(self.cursor_column).is_some_and(is_there) {
            let place = columns.iter().position(is_there);
            let place = place.or_else(|| columns.iter().position(|it| !it.entries.is_empty()));
            self.cursor_column = place.unwrap_or_default();
            if let Some(column) = columns.get(self.cursor_column)
                && !is_there(column)
            {
                let first = column.entries.first();
                self.cursor = first.map(|it| shown[*it].id.clone());
            }
        }
        let count = self.lists.columns.len();
        let columns = (0..count).map(|at| self.board_column(at, &field, window, cx));
        let columns: Vec<_> = columns.collect();
        div()
            .id("database-board")
            .role(Role::Group)
            .aria_label(format!("Board by {}", field.name))
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_board_key))
            .test_support()
            .size_full()
            .overflow_x_scroll()
            .track_scroll(&self.lists.across)
            .flex()
            .gap_2()
            .px_3()
            .pb_3()
            .children(columns)
            .into_any_element()
    }

    fn board_column(
        &self,
        at: usize,
        field: &Field,
        _: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let of = &self.lists.columns[at];
        let label = of.tag.as_ref().map(|it| it.label.clone().into());
        let label = label.unwrap_or_else(|| self.name_without(field));
        let count = of.entries.len();
        let sizes = of
            .entries
            .iter()
            .map(|it| size(px(0.), px(self.lists.heights[*it])));
        let sizes = Rc::new(sizes.collect::<Vec<_>>());
        let id = id_of(of.tag.as_ref());
        let scroll = self.lists.scrolls.get(&id).cloned();
        let scroll = scroll.unwrap_or_else(VirtualListScrollHandle::new);
        let may_move = self.may_move();
        let from = of.tag.as_ref().map(|it| it.id.clone());
        let list = v_virtual_list(
            cx.entity(),
            SharedString::from(format!("column-cards-{id}")),
            sizes,
            move |this, range: Range<usize>, window, cx| {
                let Some(column) = this.lists.columns.get(at) else {
                    return Vec::new();
                };
                let entries = column.entries.clone();
                let data = this.data.clone();
                let shown = &data.shown.entries;
                let id = |it: usize| &shown[entries[it]].id;
                let mut cursor = None;
                if this.cursor_column == at && !entries.is_empty() {
                    let now = (0..entries.len()).find(|it| Some(id(*it)) == this.cursor.as_ref());
                    let mut now = now.unwrap_or_default();
                    stay_in_view(&mut now, &range, entries.len());
                    this.cursor = Some(id(now).clone());
                    cursor = Some(now);
                }
                let cards = range.filter_map(|row| {
                    let entry = shown.get(*entries.get(row)?)?;
                    let has_cursor = cursor == Some(row);
                    let card = this.card(entry, at, has_cursor, window, cx);
                    let card = this.with_place(card, has_cursor).aria_position_in_set(row);
                    let held = Held {
                        entry: entry.id.clone(),
                        from: from.clone(),
                        title: this.data.title(entry),
                    };
                    Some(card.when(may_move, |card| {
                        card.on_drag(held, |held, _, _, cx| cx.new(|_| held.clone()))
                    }))
                });
                cards.collect::<Vec<_>>()
            },
        );
        let list = list.size_full().p_0p5().track_scroll(&scroll);
        let add = self.may.is_ok().then(|| {
            let (tag, of) = (of.tag.clone(), field.id.clone());
            Button::new(("add-in-column", at))
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .accessibility_label(format!("Add entry in {label}"))
                .tooltip("Add entry")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let values = tag.iter().map(|it| {
                        let tags = Value::Tags(vec![it.clone()]);
                        (of.clone(), tags)
                    });
                    this.add_entry(values.collect(), cx);
                }))
        });
        let head = ColumnHeader::new(label.clone(), count);
        let head = match add {
            Some(add) => head.action(add),
            None => head,
        };
        let to = of.tag.clone();
        let selected = cx.roles().selected;
        column(cx)
            .id(("board-column", at))
            .role(Role::List)
            .aria_label(label)
            .aria_size_of_set(count)
            .test_support()
            .flex_shrink_0()
            .w(px(measures(self.view.size).0 + 24.))
            .h_full()
            .when(may_move, |it| {
                it.drag_over::<Held>(move |style, _, _, _| style.bg(selected))
                    .on_drop(cx.listener(move |this, held: &Held, _, cx| {
                        this.move_card(&held.entry, held.from.as_deref(), to.as_ref(), cx);
                    }))
            })
            .child(head)
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(list)
                    .vertical_scrollbar(&scroll),
            )
            .into_any_element()
    }

    /// The layout can't be drawn, because it is about a field that isn't there.
    pub(super) fn no_field(&self, text: &'static str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("no-field")
            .track_focus(&self.focus)
            .size_full()
            .p_6()
            .child(super::cell::says("needs-field", text, cx))
            .into_any_element()
    }
}
