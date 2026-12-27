//! Entries as cards: in a grid here, and the same card on the board.

use std::{ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, Context, IntoElement, KeyDownEvent, ObjectFit, Role, ScrollStrategy, SharedString,
    Window,
    assets::IconName,
    base::{ObservedElement, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable, h_flex, scroll::ScrollableElement, v_flex, v_virtual_list,
    },
    div, img,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf::Media,
    wiki::databases::{CardSize, Entry, Field, Kind, Layout, Ref, Value},
};

use super::{DatabaseView, PANEL, cell::on_one_line};
use crate::{
    panel::rich_text::Picture,
    releases::row_after,
    shortcuts::LIST,
    theme::{ActiveRoles, focus_ring},
    ui::{name, stay_in_view},
};

const GAP: f32 = 8.;
const EDGE: f32 = 10.;
const LINE: f32 = 24.;

/// How wide a card is at least, and how high its picture is.
pub(super) fn measures(size: CardSize) -> (f32, f32) {
    match size {
        CardSize::Small => (180., 96.),
        CardSize::Medium => (240., 136.),
        CardSize::Large => (340., 200.),
    }
}

impl DatabaseView {
    /// The field with the picture. One that is chosen and gone gives nothing.
    fn cover_field(&self) -> Option<&Field> {
        let on = self.view.cover.as_ref()?;
        let mut fields = self.database.fields.iter();
        let field = fields.find(|it| it.id == on.id)?;
        (field.kind == Kind::Files).then_some(&**field)
    }

    /// What stands below the title: what shows and isn't empty.
    fn card_fields<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a Field> {
        let title = self.database.fields.first().map(|it| &*it.id);
        let cover = self.cover_field().map(|it| &*it.id);
        let fields = self.data.shown.fields.iter().map(|it| &**it);
        fields.filter(move |it| {
            let is_own = Some(&*it.id) == title || Some(&*it.id) == cover;
            !is_own && *entry.value(&it.id) != Value::Empty
        })
    }

    /// How high the card of an entry is, with the room below it.
    pub(super) fn card_height(&self, entry: &Entry) -> f32 {
        let cover = match self.cover_field() {
            Some(_) => measures(self.view.size).1,
            None => 0.,
        };
        let lines = 1 + self.card_fields(entry).count();
        cover + EDGE * 2. + LINE * lines as f32 + GAP
    }

    pub(super) fn body_width(&self) -> f32 {
        let has_panel = self.panel.is_some() && !self.is_narrow();
        let panel = if has_panel { PANEL } else { px(0.) };
        f32::from(self.width.get() - panel)
    }

    fn cover(&self, entry: &Entry, cx: &Context<Self>) -> Option<AnyElement> {
        let field = self.cover_field()?;
        let height = px(measures(self.view.size).1);
        let file = match entry.value(&field.id) {
            Value::Refs(refs) => refs.iter().find_map(|it| match it {
                Ref::File(id) => Some(id.clone()),
                _ => None,
            }),
            _ => None,
        };
        let picture = file.map(|id| {
            let media = Media {
                media_id: Some(id),
                ..Media::default()
            };
            self.media.read(cx).known.borrow_mut().look(&media)
        });
        let room = div()
            .flex_shrink_0()
            .w_full()
            .h(height)
            .rounded_t(cx.theme().radius)
            .overflow_hidden()
            .bg(cx.roles().sunken);
        let drawn = match picture {
            Some(Picture::Ready(image) | Picture::Film(image)) => {
                let image = img(image).size_full().object_fit(ObjectFit::Cover);
                room.child(image.rounded_t(cx.theme().radius))
            }
            Some(_) => {
                let icon = Icon::new(IconName::Image).text_color(cx.roles().text_muted);
                room.child(h_flex().size_full().justify_center().child(icon))
            }
            None => room,
        };
        Some(drawn.into_any_element())
    }

    /// `key` tells it apart from the same entry in another column.
    pub(super) fn card(
        &self,
        entry: &Entry,
        key: usize,
        has_cursor: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
        let roles = cx.roles();
        let title = self.data.title(entry);
        let fields: Vec<_> = self.card_fields(entry).collect();
        let said = fields
            .iter()
            .map(|it| format!("{}: {}", it.name, self.data.words(it, entry)));
        let said = [title.to_string()].into_iter().chain(said);
        let said = said.collect::<Vec<_>>().join(". ");
        let is_open = self.open_id() == Some(&entry.id);
        let is_stopped = self.data.stopped.keys().any(|it| it.0 == entry.id);
        let lines = fields.iter().map(|field| {
            let id = format!("card-{key}-{}-{}", entry.id, field.id);
            h_flex()
                .id(SharedString::from(format!("line-{id}")))
                .h(px(LINE))
                .min_w_0()
                .gap_1p5()
                .text_xs()
                .map(|line| {
                    let value = self.data.draw(&id, field, entry, cx);
                    if field.kind == Kind::Checkbox {
                        // A box says nothing without its name.
                        return line
                            .child(value)
                            .child(name("box", on_one_line(&field.name)));
                    }
                    let icon = Icon::new(super::cell::icon(&field.kind)).xsmall();
                    line.child(icon.flex_shrink_0().text_color(roles.text_muted))
                        .child(div().flex_1().min_w_0().child(value))
                })
        });
        let lines: Vec<_> = lines.collect();
        let has_ring =
            has_cursor && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let (id, of) = (entry.id.clone(), entry.id.clone());
        v_flex()
            .id(SharedString::from(format!("card-{key}-{}", entry.id)))
            .role(Role::ListItem)
            .aria_label(said)
            .aria_selected(is_open)
            .test_support()
            .when(has_cursor, |it| it.track_focus(&self.focus))
            .relative()
            .w_full()
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .border_1()
            .border_color(if is_open { roles.accent } else { roles.line })
            .hover(|it| it.bg(cx.roles().raised_hover))
            .cursor_pointer()
            .children(self.cover(entry, cx))
            .child(
                v_flex()
                    .p(px(EDGE - 1.))
                    .min_w_0()
                    .child(
                        h_flex()
                            .h(px(LINE))
                            .min_w_0()
                            .gap_1()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .when(is_stopped, |it| {
                                let icon = Icon::new(IconName::TriangleAlert).xsmall();
                                it.child(icon.text_color(roles.warning))
                            })
                            .child(name("card-title", title)),
                    )
                    .children(lines),
            )
            .when(has_ring, |it| it.child(focus_ring(roles.focus, cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cursor_column = key;
                this.open_entry(&id, window, cx);
            }))
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    let Some(entry) = this.data.entry(&of).cloned() else {
                        return;
                    };
                    (this.cursor, this.cursor_column) = (Some(of.clone()), key);
                    this.menu_of_entry(&entry, None, event.position, window, cx);
                    cx.stop_propagation();
                }),
            )
    }

    /// What a key does with the entry that the keyboard is at. `false` for any other key.
    pub(super) fn key_on_entry(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self
            .cursor
            .as_ref()
            .and_then(|it| self.data.entry(it))
            .cloned()
        else {
            return false;
        };
        let keys = &event.keystroke;
        match &*keys.key {
            "enter" | "space" | "o" if !keys.modifiers.modified() => {
                self.open_entry(&entry.id, window, cx);
            }
            "f10" if keys.modifiers.shift => {
                let at = self.lists.cursor_at.get();
                self.menu_of_entry(&entry, None, at.bottom_left(), window, cx);
            }
            _ => return false,
        }
        true
    }

    fn cards_across(&self) -> usize {
        let least = measures(self.view.size).0;
        let room = self.body_width() - GAP * 3.;
        ((room / (least + GAP)) as usize).max(1)
    }

    fn on_card_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_on_entry(event, window, cx) {
            return cx.stop_propagation();
        }
        let count = self.data.shown.entries.len();
        let across = self.cards_across();
        let now = self.cursor.as_ref().and_then(|it| self.row_of(it));
        let now = now.unwrap_or_default();
        let to = match &*event.keystroke.key {
            _ if event.keystroke.modifiers.modified() => return,
            "left" => now.saturating_sub(1),
            "right" => now + 1,
            "up" => now.checked_sub(across).unwrap_or(now),
            "down" if now + across < count => now + across,
            "down" => now,
            _ => match row_after(now, count, event) {
                Some(to) => to,
                None => return,
            },
        };
        let to = to.min(count.saturating_sub(1));
        self.cursor = self.data.shown.entries.get(to).map(|it| it.id.clone());
        let scroll = &self.lists.cards;
        scroll.scroll_to_item(to / across, ScrollStrategy::Nearest);
        self.focus.focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn draw_cards(&self, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        let across = self.cards_across();
        let rows = self.lists.heights.chunks(across).map(|row| {
            let height = row.iter().copied().fold(0., f32::max);
            size(px(0.), px(height))
        });
        let rows = Rc::new(rows.collect::<Vec<_>>());
        let count = rows.len();
        let list = v_virtual_list(
            cx.entity(),
            "database-cards",
            rows,
            move |this, range: Range<usize>, window, cx| {
                let data = this.data.clone();
                let entries = &data.shown.entries;
                let mut at = this.cursor.as_ref().and_then(|it| this.row_of(it));
                let mut row = at.unwrap_or_default() / across;
                stay_in_view(&mut row, &range, count);
                if at.is_none_or(|it| it / across != row) {
                    at = Some((row * across).min(entries.len().saturating_sub(1)));
                    this.cursor = at.and_then(|at| Some(entries.get(at)?.id.clone()));
                }
                let rows = range.map(|row| {
                    let first = row * across;
                    let cards = (first..first + across).map(|it| {
                        let card = entries.get(it).map(|entry| {
                            let has_cursor = Some(it) == at;
                            let card = this.card(entry, 0, has_cursor, window, cx);
                            this.with_place(card, has_cursor).aria_position_in_set(it)
                        });
                        div().flex_1().min_w_0().children(card)
                    });
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(GAP))
                        .children(cards.collect::<Vec<_>>())
                });
                rows.collect::<Vec<_>>()
            },
        );
        let list = list
            .size_full()
            .px_3()
            .pt_1()
            .track_scroll(&self.lists.cards);
        div()
            .id("cards")
            .role(Role::List)
            .aria_label(self.title.clone())
            .aria_size_of_set(self.data.shown.entries.len())
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_card_key))
            .test_support()
            .size_full()
            .child(list)
            .vertical_scrollbar(&self.lists.cards)
            .into_any_element()
    }

    /// Remembers where the entry is that the keyboard is at, for its menu.
    pub(super) fn with_place(
        &self,
        card: ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>,
        has_cursor: bool,
    ) -> ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
        use gpui_kit::component::ElementExt;
        let at = self.lists.cursor_at.clone();
        card.when(has_cursor, |it| {
            it.on_prepaint(move |bounds, _, _| at.set(bounds))
        })
    }

    /// Works out what the cards, the columns and the days need, once for every change.
    pub(super) fn sort_out_layout(&mut self) {
        let heights = match self.view.layout {
            Layout::Cards | Layout::Board => {
                let entries = self.data.shown.entries.iter();
                entries.map(|it| self.card_height(it)).collect()
            }
            _ => Vec::new(),
        };
        self.lists.heights = heights;
        self.lists.columns = match self.view.layout {
            Layout::Board => self.sort_in_columns(),
            _ => Vec::new(),
        };
        self.days.entries = match self.view.layout {
            Layout::Calendar | Layout::Timeline => self.sort_by_day(),
            _ => Vec::new(),
        };
    }
}
