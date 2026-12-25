//! The pinned fields of a work item: which they are, their order, and how someone changes that.

use std::time::Instant;

use gpui_kit::{
    Context, CursorStyle, Div, DragMoveEvent, IntoElement, MouseButton, MouseDownEvent, Pixels,
    Point, Render, SharedString, Stateful, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        menu::{PopupMenu, PopupMenuItem},
        notification::Notification,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{model::WorkItem, store::Store};
use serde_json::{Value, json};

use super::{
    Content, Open, Panel,
    fields::{Field, How},
};
use crate::{
    board::{FASTEST, pull},
    fields::FormOf,
    shortcuts::CardMenu,
    theme::{ActiveRoles, left_behind, lifted_shadow, seen, unseen},
};

/// As in Jira. Only those that show count, because the others can't be unpinned.
const MOST: usize = 50;
/// This far above and below the pinned fields a drop still counts. About a row.
const NEAR: Pixels = px(32.);

/// The pinned fields of every work item of one space and work type.
pub(super) struct Pins {
    /// The setting with them. `None` when Jira left out what the work item is.
    setting: Option<String>,
    /// In order, also those that this work item doesn't have.
    ids: Vec<String>,
    /// Whether someone changed them.
    is_chosen: bool,
}

impl Pins {
    pub fn of(store: &Store, item: &WorkItem, at_first: impl FnOnce() -> Vec<String>) -> Pins {
        let about = FormOf::of(item);
        let setting = about.map(|it| format!("app.fields.{}.{}", it.space, it.work_type));
        let stored = setting.as_ref().and_then(|name| store.setting(name).ok()?);
        let chosen = stored.and_then(|json| {
            let json: Value = serde_json::from_str(&json).ok()?;
            let ids = json["pinned"].as_array()?.iter();
            Some(ids.filter_map(|id| Some(id.as_str()?.into())).collect())
        });
        Pins {
            setting,
            is_chosen: chosen.is_some(),
            ids: chosen.unwrap_or_else(at_first),
        }
    }

    /// Puts the pinned ones in front.
    pub fn sort(&self, mut fields: Vec<Field>) -> Vec<Field> {
        let place = |field: &Field| self.ids.iter().position(|id| *id == field.id);
        for field in &mut fields {
            // That one is at the top of the panel.
            field.is_pinned = !field.is_lock() && place(field).is_some();
        }
        fields.sort_by_key(|field| match field.is_pinned {
            true => place(field).unwrap_or(usize::MAX),
            false => usize::MAX,
        });
        fields
    }

    /// The ids after a field moved to just before or after another one.
    fn moved(&self, field: &str, to: &str, is_after: bool) -> Vec<String> {
        let mut ids = self.ids.clone();
        ids.retain(|id| id != field);
        if let Some(at) = ids.iter().position(|id| id == to) {
            ids.insert(at + usize::from(is_after), field.into());
            return ids;
        }
        self.ids.clone()
    }
}

impl Content {
    /// The pinned fields that show, from top to bottom.
    fn pinned(&self) -> Vec<&str> {
        let pinned = self.fields.iter().filter(|field| field.is_pinned);
        pinned.map(|field| field.id.as_str()).collect()
    }
}

/// A pinned field in the hand. The panel knows where it can go.
struct InHand;

/// What moves with the pointer.
struct Carried {
    name: SharedString,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("carried")
            .test_support()
            .px_4()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            // It isn't inside anything that sets one.
            .text_color(cx.roles().text)
            .child(self.name.clone())
    }
}

pub(super) struct Dragged {
    field: String,
    /// The field that it goes next to, and whether it goes after that one.
    to: Option<(String, bool)>,
    is_scrolling: bool,
    /// When it last scrolled.
    scrolled: Option<Instant>,
    _keys: Subscription,
}

impl Panel {
    /// What a field in the hand needs in every frame.
    pub(super) fn carry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            // It was dropped elsewhere. Nothing tells when that happens.
            self.dragged = None;
        }
        if self.dragged.is_some() {
            if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
            }
            self.scroll_at_edges(window, cx);
        }
    }

    /// The field in the hand.
    fn dragged(&self, cx: &Context<Self>) -> Option<&Dragged> {
        self.dragged.as_ref().filter(|_| cx.has_active_drag())
    }

    /// What scrolls. A field in the hand goes to the nearest place among the pinned ones.
    pub(super) fn takes_fields(
        &self,
        body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        body.on_drag_move(cx.listener(|this, event: &DragMoveEvent<InHand>, _, cx| {
            this.aim(event.event.position, cx);
        }))
        .on_drop(cx.listener(|this, _: &InHand, _, cx| {
            if let Some(dragged) = this.dragged.take()
                && let Some((to, is_after)) = dragged.to
            {
                this.move_field(&dragged.field, &to, is_after, cx);
            }
            cx.notify();
        }))
    }

    /// A row with what changes its place: its menu, and a handle when it is pinned.
    pub(super) fn arranged(
        &self,
        row: Stateful<Div>,
        open: &Open,
        field: &Field,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = cx.roles();
        let id = field.id.clone();
        let dragged = self.dragged(cx);
        let is_open = open.fields.in_place.as_ref();
        let is_open = is_open.is_some_and(|it| it.field == id);
        let line = dragged.and_then(|it| it.to.as_ref().filter(|to| to.0 == id).map(|to| to.1));
        let is_in_hand = dragged.is_some_and(|it| it.field == id);
        let is_dragging = dragged.is_some();

        // The keyboard stops here when there is nothing else in the row. On other rows,
        // Shift+F10 opens the same menu.
        let is_plain = matches!(field.how, How::Plain);
        let button = open.fields.buttons.get(&id).filter(|_| is_plain);
        let has_keyboard =
            button.is_some_and(|it| it.is_focused(window)) && window.last_input_was_keyboard();
        let more = Button::new(SharedString::from(format!("arrange-{id}")))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Ellipsis).text_color(roles.text_muted))
            .tab_stop(is_plain)
            .when_some(button, |more, button| more.track_focus(button))
            .tooltip("More actions")
            .accessibility_label(format!("More actions for {}", field.name))
            .on_click({
                let id = id.clone();
                cx.listener(move |this, _, window, cx| this.arrange(&id, window, cx))
            });
        // Not `invisible`, because Tab skips what isn't drawn.
        let more = div()
            .absolute()
            .top(px(6.))
            .right(px(if field.has_pencil() { 24. } else { 0. }))
            .rounded(cx.theme().radius_tokens().sm)
            .bg(roles.hover)
            // The value below it would take this click too.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!has_keyboard, |more| {
                unseen(more).when(!is_dragging, |more| more.group_hover("field", seen))
            })
            .child(more);

        let grip = field.is_pinned.then(|| {
            let (panel, name) = (cx.weak_entity(), field.name.clone());
            let field = id.clone();
            div()
                .id(SharedString::from(format!("grip-{id}")))
                .test_support()
                .absolute()
                // Next to where the edge of the panel is dragged.
                .left(px(5.))
                .top_0()
                .h_8()
                .w(px(11.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_grab()
                .map(unseen)
                .when(!is_dragging, |grip| grip.group_hover("field", seen))
                .child(
                    Icon::new(IconName::GripVertical)
                        .xsmall()
                        .text_color(roles.text_muted),
                )
                .on_drag(InHand, move |_, _, _, cx| {
                    let _ = panel.update(cx, |this, cx| this.pick_up(field.clone(), cx));
                    let name = name.clone();
                    cx.new(|_| Carried { name })
                })
        });

        let line = line.map(|is_after| {
            let line = div().absolute().left_4().right_0().h(px(2.)).rounded_full();
            let line = line.bg(roles.accent_text);
            match is_after {
                true => line.bottom(px(-1.)),
                false => line.top(px(-1.)),
            }
        });

        let (rows, row_id) = (open.fields.rows.clone(), id.clone());
        row.group("field")
            .relative()
            // The handle is in the margin of the panel, and the pointer is on the row there too.
            .ml(px(-16.))
            .pl_4()
            .on_prepaint(move |bounds, _, _| {
                rows.borrow_mut().insert(row_id.clone(), bounds);
            })
            .when(is_in_hand, left_behind)
            .children(grip)
            .on_action({
                let id = id.clone();
                cx.listener(move |this, _: &CardMenu, window, cx| {
                    // Taken here too when it does nothing, or the menu of the card opens over an
                    // unsaved edit.
                    if !is_open {
                        this.arrange(&id, window, cx);
                    }
                })
            })
            // An open editor has things of its own there, and its own menu.
            .when(!is_open, |row| {
                row.child(more).on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.arrange(&id, window, cx);
                    }),
                )
            })
            .children(line)
    }

    fn pick_up(&mut self, field: String, cx: &mut Context<Self>) {
        let panel = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = panel.update(cx, |this, cx| {
                    this.dragged = None;
                    cx.notify();
                });
            }
        });
        self.dragged = Some(Dragged {
            field,
            to: None,
            is_scrolling: false,
            scrolled: None,
            _keys: keys,
        });
        cx.notify();
    }

    /// Finds the place for the field in the hand. Pinned fields look like the others, so a bit
    /// above and below them counts too.
    fn aim(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(open), Some(content), Some(dragged)) =
            (&self.open, self.content(), &self.dragged)
        else {
            return;
        };
        let pinned = content.pinned();
        let to = (|| {
            let rows = open.fields.rows.borrow();
            let row = |id: &str| rows.get(id).copied();
            let (first, last) = (row(pinned.first()?)?, row(pinned.last()?)?);
            let is_near = (first.top() - NEAR..=last.bottom() + NEAR).contains(&at.y)
                && open.scroll.bounds().contains(&at);
            if !is_near {
                return None;
            }
            let from = pinned.iter().position(|id| *id == dragged.field)?;
            let is_above = |id: &&&str| row(id).is_some_and(|row| row.center().y < at.y);
            let slot = pinned.iter().filter(is_above).count();
            // There it is already.
            if slot == from || slot == from + 1 {
                return None;
            }
            // Always before the one below. Two names for one place would make the line jump.
            Some(match pinned.get(slot) {
                Some(below) => (below.to_string(), false),
                None => (pinned.last()?.to_string(), true),
            })
        })();
        if let Some(dragged) = self.dragged.as_mut().filter(|it| it.to != to) {
            dragged.to = to;
            cx.notify();
        }
    }

    /// Scrolls the panel while a field is held near its top or bottom, like the board does.
    fn scroll_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ends = self.content().and_then(|content| {
            let rows = self.open.as_ref()?.fields.rows.borrow();
            let pinned = content.pinned();
            Some((
                rows.get(*pinned.first()?)?.top(),
                rows.get(*pinned.last()?)?.bottom(),
            ))
        });
        let (Some(open), Some(dragged), Some((top, bottom))) =
            (&self.open, &mut self.dragged, ends)
        else {
            return;
        };
        let (at, view) = (window.mouse_position(), open.scroll.bounds());
        let pull = match view.left() <= at.x && at.x <= view.right() {
            true => pull(at.y, view.top(), view.bottom()),
            false => 0.,
        };
        // Past the pinned fields there is no place for it.
        let pull = match pull < 0. {
            true if top >= at.y => 0.,
            false if bottom <= at.y => 0.,
            _ => pull,
        };
        let scroll = open.scroll.clone();
        let was = scroll.offset();
        let place = move |by: Pixels| (was.y - by).clamp(-scroll.max_offset().y, px(0.));
        // At the end there is nothing to scroll.
        if place(px(pull)) == was.y {
            dragged.scrolled = None;
            return;
        }
        // The pointer can move several times in a frame.
        if std::mem::replace(&mut dragged.is_scrolling, true) {
            return;
        }
        let scroll = open.scroll.clone();
        let panel = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = panel.update(cx, |this, cx| {
                let Some(dragged) = &mut this.dragged else {
                    return;
                };
                dragged.is_scrolling = false;
                let now = Instant::now();
                let since = dragged.scrolled.replace(now);
                let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
                // After a hiccup it doesn't jump.
                let step = px(pull * FASTEST * since.clamp(0.004, 0.032));
                scroll.set_offset(point(was.x, place(step)));
                this.aim(at, cx);
                cx.notify();
            });
        });
    }

    /// Opens the menu of a field.
    fn arrange(&mut self, field: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(content) = self.content().filter(|it| it.pins.setting.is_some()) else {
            return;
        };
        let Some(field) = content.fields.iter().find(|it| it.id == field) else {
            return;
        };
        let pinned = content.pinned();
        let at = pinned.iter().position(|id| *id == field.id);
        let above = at.and_then(|at| Some(pinned.get(at.checked_sub(1)?)?.to_string()));
        let below = at.and_then(|at| Some(pinned.get(at + 1)?.to_string()));
        let (is_full, is_chosen) = (pinned.len() >= MOST, content.pins.is_chosen);
        let (id, name) = (field.id.clone(), field.name.clone());
        let rows = self.open.as_ref().map(|open| open.fields.rows.borrow());
        let row = rows.and_then(|rows| rows.get(&id).copied());
        let spot = match row.filter(|_| window.last_input_was_keyboard()) {
            Some(row) => row.bottom_left(),
            None => window.mouse_position(),
        };
        let panel = cx.weak_entity();
        let shell = self.shell.clone();
        // The panel is being changed now, and the menu looks where it has the keyboard.
        window.defer(cx, move |window, cx| {
            type Act = Box<dyn Fn(&mut Panel, &mut Context<Panel>)>;
            let act = |name: &'static str, act: Act| {
                let panel = panel.clone();
                PopupMenuItem::new(name).on_click(move |_, _, cx| {
                    let _ = panel.update(cx, |panel, cx| act(panel, cx));
                })
            };
            let to = |to: Option<String>, name, is_after| {
                let id = id.clone();
                let is_off = to.is_none();
                let to = to.unwrap_or_default();
                let go = act(
                    name,
                    Box::new(move |panel, cx| {
                        panel.move_field(&id, &to, is_after, cx);
                    }),
                );
                go.disabled(is_off)
            };
            let pin = |name, is_pinned| {
                let id = id.clone();
                act(
                    name,
                    Box::new(move |panel, cx| panel.pin(&id, is_pinned, cx)),
                )
            };
            let menu = PopupMenu::build(window, cx, |menu, _, _| {
                let menu = menu.accessibility_label(format!("Actions for {name}"));
                let menu = match at {
                    Some(_) => menu
                        .item(to(above, "Move up", false))
                        .item(to(below, "Move down", true))
                        .item(pin("Remove pin", false)),
                    None if is_full => {
                        menu.item(pin("Pin (50 fields are pinned)", true).disabled(true))
                    }
                    None => menu.item(pin("Pin", true)),
                };
                menu.when(is_chosen, |menu| {
                    let reset = act(
                        "Reset pinned fields",
                        Box::new(|panel, cx| panel.reset_pins(cx)),
                    );
                    menu.separator().item(reset)
                })
            });
            let _ = shell.update(cx, |shell, cx| {
                shell.open_menu(spot, menu, window, cx);
            });
        });
    }

    fn pin(&mut self, field: &str, is_pinned: bool, cx: &mut Context<Self>) {
        let Some(content) = self.content() else {
            return;
        };
        let mut ids = content.pins.ids.clone();
        ids.retain(|id| id != field);
        if is_pinned {
            ids.push(field.into());
        }
        self.set_pins(ids, cx);
    }

    fn move_field(&mut self, field: &str, to: &str, is_after: bool, cx: &mut Context<Self>) {
        if let Some(content) = self.content() {
            let ids = content.pins.moved(field, to, is_after);
            self.set_pins(ids, cx);
        }
    }

    /// Back to what Jirst pins itself. That can be undone, because it takes away a whole order.
    fn reset_pins(&mut self, cx: &mut Context<Self>) {
        let Some(content) = self.content() else {
            return;
        };
        let Some(setting) = content.pins.setting.clone() else {
            return;
        };
        let before = content.pins.ids.clone();
        self.save_pins(&setting, None, cx);
        let panel = cx.weak_entity();
        let text = "Pinned fields are reset for all work items of this type in this space";
        let said = Notification::success(text).action(move |_, _, cx| {
            let (panel, setting, before) = (panel.clone(), setting.clone(), before.clone());
            Button::new("undo-reset")
                .label("Undo")
                .on_click(cx.listener(move |this, _, window, cx| {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.save_pins(&setting, Some(before.clone()), cx);
                    });
                    this.dismiss(window, cx);
                }))
        });
        // An old one would also take back what was pinned since.
        let said = said.autohide(true);
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.notify(said, cx));
        });
    }

    fn set_pins(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if let Some(setting) = self.content().and_then(|it| it.pins.setting.clone()) {
            self.save_pins(&setting, Some(ids), cx);
        }
    }

    /// Without a list, they are as Jirst pins them itself.
    fn save_pins(&mut self, setting: &str, ids: Option<Vec<String>>, cx: &mut Context<Self>) {
        let value = ids.map(|ids| json!({ "pinned": ids }).to_string());
        let saved = {
            let mut store = self.copy.store.borrow_mut();
            let store = store.as_mut();
            store.map(|store| store.set_setting(setting, &value.unwrap_or_default()))
        };
        if let Some(Err(error)) = saved {
            let shell = self.shell.clone();
            let text = format!("Jirst couldn't save the pinned fields: {error}");
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.notify(Notification::error(text), cx);
                });
            });
        }
        self.read(cx);
    }
}
