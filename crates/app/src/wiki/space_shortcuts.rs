//! The shortcuts that someone keeps in a space: content, a space, or an address, in their own order.
//! Confluence has no request for those of its own sidebar, so these are only on this computer.

use gpui_kit::{
    AnyElement, App, AppContext, BoxShadow, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    permalink::{self, SiteLink},
    store::StoreError,
    wiki::{Life, Store},
};
use serde::{Deserialize, Serialize};

use super::{
    links::{How, Link, look_of},
    page::Where,
    screens::WikiScreen,
    tree::letters,
    tree_view::TreeView,
};
use crate::{
    edit::link::{NO_ADDRESS, address, is_address},
    message::Notification,
    palette::Command,
    screens::Screen,
    shell::Shell,
    shortcuts::LIST,
    theme::{ActiveRoles, left_behind, lifted_shadow, ring, seen, unseen},
    ui::{name, problem, wrong},
};

/// With the id of a space behind it, the setting with its shortcuts.
const SHORTCUTS: &str = "app.confluence.shortcuts.";
const ROW: Pixels = px(28.);
/// More of them scroll, or there is no room for the tree. Half a row says that there are more.
const MOST_IN_VIEW: f32 = 6.5;
/// Longer than any title in Confluence.
const LONGEST: usize = 255;

/// Content and spaces go by their id. Their title is the one in the copy, so it goes when this person
/// may not see them any more.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shortcut {
    Content(u64),
    Space(u64),
    /// Without a name it is the address itself.
    Address {
        url: String,
        name: String,
    },
}

/// What a shortcut looks like now.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    name: SharedString,
    icon: IconName,
    emoji: Option<String>,
    /// There is nothing to open, as far as the copy knows.
    is_gone: bool,
}

pub struct Shortcuts {
    all: Vec<Shortcut>,
    /// One for each of those.
    shown: Vec<Shown>,
    /// What is stored can be read, so it may be replaced.
    can_save: bool,
    cursor: usize,
    /// Of the whole list.
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The one in the hand.
    pub(super) moving: Option<usize>,
    /// Escape puts back what is in the hand.
    keys: Option<Subscription>,
}

impl Shortcuts {
    pub fn new(cx: &App) -> Shortcuts {
        Shortcuts {
            all: Vec::new(),
            shown: Vec::new(),
            can_save: true,
            cursor: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            moving: None,
            keys: None,
        }
    }

    pub fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.last_input_was_keyboard()
    }

    pub fn has(&self, id: u64) -> bool {
        self.all.contains(&Shortcut::Content(id))
    }
}

/// A new page gets another id once Confluence has it, and the copy still knows the old one.
fn now(store: &Store, it: &Shortcut) -> Result<Shortcut, StoreError> {
    let content = match it {
        Shortcut::Content(id) => store.content(*id)?,
        _ => None,
    };
    Ok(content.map_or_else(|| it.clone(), |it| Shortcut::Content(it.id)))
}

fn look(store: &Store, it: &Shortcut) -> Result<Shown, StoreError> {
    let gone = |what: &str, icon| -> Result<Shown, StoreError> {
        let name = match store.is_copied()? {
            true => format!("{what} that you can't open any more"),
            false => format!("{what} that isn't copied yet"),
        };
        Ok(Shown {
            name: name.into(),
            icon,
            emoji: None,
            is_gone: true,
        })
    };
    Ok(match it {
        Shortcut::Content(id) => {
            let content = store.content(*id)?;
            let Some(content) = content.filter(|it| it.status != Life::Trashed) else {
                return gone("A page", IconName::FileText);
            };
            Shown {
                name: match content.title.trim() {
                    "" => "Untitled".into(),
                    title => title.to_string().into(),
                },
                icon: look_of(content.kind, content.live).0,
                emoji: content.extras.and_then(|it| letters(&it.emoji?)),
                is_gone: false,
            }
        }
        Shortcut::Space(id) => match store.space(*id)? {
            Some(space) => Shown {
                name: space.name.into(),
                icon: IconName::BookOpen,
                emoji: None,
                is_gone: false,
            },
            None => return gone("A space", IconName::BookOpen),
        },
        address @ Shortcut::Address { .. } => shown_address(address),
    })
}

fn shown_address(it: &Shortcut) -> Shown {
    let name = match it {
        Shortcut::Address { url, name } if name.is_empty() => {
            let short = url.split_once("://").map_or(&**url, |it| it.1);
            short.trim_end_matches('/').to_string()
        }
        Shortcut::Address { name, .. } => name.clone(),
        // Without a copy nobody knows what these are.
        Shortcut::Content(_) => "A page that isn't copied yet".into(),
        Shortcut::Space(_) => "A space that isn't copied yet".into(),
    };
    Shown {
        name: name.into(),
        icon: match it {
            Shortcut::Content(_) => IconName::FileText,
            Shortcut::Space(_) => IconName::BookOpen,
            Shortcut::Address { .. } => IconName::Link,
        },
        emoji: None,
        is_gone: !matches!(it, Shortcut::Address { .. }),
    }
}

/// There is at most one message about them.
struct Said;

/// A shortcut in the hand.
#[derive(Clone)]
struct Held {
    at: usize,
    name: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .max_w(px(240.))
            .truncate()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(cx.roles().text)
            .child(self.name.clone())
    }
}

impl TreeView {
    #[cfg(test)]
    pub fn shortcut_focus(&self) -> FocusHandle {
        self.shortcuts.focus.clone()
    }

    /// `None` when Jirst can't read them.
    fn stored_shortcuts(&self, space: u64) -> Option<Vec<Shortcut>> {
        match self.setting(&format!("{SHORTCUTS}{space}")) {
            Ok(None) => Some(Vec::new()),
            Ok(Some(json)) => serde_json::from_str(&json).ok(),
            Err(_) => None,
        }
    }

    fn store_shortcuts(&self, space: u64, all: &[Shortcut]) -> bool {
        let json = serde_json::to_string(all);
        json.is_ok_and(|json| self.save(&format!("{SHORTCUTS}{space}"), &json))
    }

    /// Another space opened.
    pub(super) fn read_shortcuts(&mut self, space: u64, cx: &mut Context<Self>) {
        let stored = self.stored_shortcuts(space);
        self.shortcuts.can_save = stored.is_some();
        self.shortcuts.all = stored.unwrap_or_default();
        self.shortcuts.cursor = 0;
        self.shortcuts.moving = None;
        self.name_shortcuts(cx);
    }

    /// Reads their titles again.
    pub(super) fn name_shortcuts(&mut self, cx: &mut Context<Self>) {
        let all = &self.shortcuts.all;
        if all.is_empty() {
            self.shortcuts.shown.clear();
            return;
        }
        let read = self.copy.read(|store| {
            let ids = all.iter().map(|it| now(store, it));
            let ids = ids.collect::<Result<Vec<_>, _>>()?;
            let shown = ids.iter().map(|it| look(store, it));
            Ok((shown.collect::<Result<Vec<_>, _>>()?, ids))
        });
        let shown = match read {
            Ok(Some((shown, ids))) => {
                if ids != self.shortcuts.all {
                    self.shortcuts.all = ids;
                    self.save_shortcuts();
                }
                shown
            }
            // No title is better than one of something that went.
            Ok(None) | Err(_) => all.iter().map(shown_address).collect(),
        };
        if self.shortcuts.shown != shown {
            self.shortcuts.shown = shown;
            cx.notify();
        }
    }

    fn save_shortcuts(&self) -> bool {
        let space = self.space().filter(|_| self.shortcuts.can_save);
        space.is_some_and(|space| self.store_shortcuts(space, &self.shortcuts.all))
    }

    fn say_not_saved(&self, cx: &mut Context<Self>) {
        let text = "Jirst couldn't save your shortcuts, so nothing changed. Try again.";
        self.say(Notification::error(text), cx);
    }

    /// Changes the list and remembers that. Tells whether it could.
    fn change_shortcuts(
        &mut self,
        act: impl FnOnce(&mut Vec<Shortcut>),
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.shortcuts.can_save {
            let text = "Jirst can't read the shortcuts of this space, so it leaves them alone.";
            self.say(Notification::error(text), cx);
            return false;
        }
        let before = self.shortcuts.all.clone();
        act(&mut self.shortcuts.all);
        if !self.save_shortcuts() {
            self.shortcuts.all = before;
            self.say_not_saved(cx);
            return false;
        }
        let last = self.shortcuts.all.len().saturating_sub(1);
        self.shortcuts.cursor = self.shortcuts.cursor.min(last);
        self.name_shortcuts(cx);
        cx.notify();
        true
    }

    fn say(&self, note: Notification, cx: &mut Context<Self>) {
        let note = note.id1::<Said>("shortcuts");
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.notify(note, cx));
        });
    }

    /// Tells whether it is there now.
    pub(super) fn add_shortcut(&mut self, new: Shortcut, cx: &mut Context<Self>) -> bool {
        if self.shortcuts.all.contains(&new) {
            self.say(Notification::info("This is a shortcut already"), cx);
            return true;
        }
        let is_added = self.change_shortcuts(|all| all.push(new), cx);
        if is_added {
            if self.look.hides_shortcuts {
                self.fold_shortcuts(cx);
            }
            let at = self.shortcuts.all.len() - 1;
            self.shortcuts.scroll.scroll_to_item(at);
            let name = self.shortcuts.shown[at].name.clone();
            let text = format!("Added {name} to your shortcuts. Only you see them.");
            self.say(Notification::success(text), cx);
        }
        is_added
    }

    pub(super) fn remove_content_shortcut(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut all = self.shortcuts.all.iter();
        if let Some(at) = all.position(|it| *it == Shortcut::Content(id)) {
            self.remove_shortcut(at, window, cx);
        }
    }

    fn remove_shortcut(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(was) = self.shortcuts.all.get(at).cloned() else {
            return;
        };
        let Some(space) = self.space() else { return };
        let name = self.shortcuts.shown[at].name.clone();
        let had_keyboard = self.shortcuts.focus.is_focused(window);
        if !self.change_shortcuts(|all| drop(all.remove(at)), cx) {
            return;
        }
        if had_keyboard && self.shortcuts.all.is_empty() {
            // The list is gone, and the keyboard with it.
            self.focus_handle(cx).focus(window, cx);
        }
        let tree = cx.weak_entity();
        let text = format!("Removed {name} from your shortcuts");
        let note = Notification::success(text).action(move |_, _, cx| {
            let (tree, was) = (tree.clone(), was.clone());
            Button::new("undo-shortcut")
                .label("Undo")
                .on_click(cx.listener(move |note, _, window, cx| {
                    note.dismiss(window, cx);
                    let was = was.clone();
                    let _ = tree.update(cx, |tree, cx| tree.put_back(space, at, was, cx));
                }))
        });
        self.say(note.autohide(true), cx);
    }

    /// "Undo" after removing it. Another space can be open by now.
    fn put_back(&mut self, space: u64, at: usize, was: Shortcut, cx: &mut Context<Self>) {
        let back = |all: &mut Vec<Shortcut>| {
            if !all.contains(&was) {
                all.insert(at.min(all.len()), was);
            }
        };
        if self.space() == Some(space) {
            self.change_shortcuts(back, cx);
            return;
        }
        let all = self.stored_shortcuts(space).map(|mut all| {
            back(&mut all);
            all
        });
        if !all.is_some_and(|all| self.store_shortcuts(space, &all)) {
            self.say_not_saved(cx);
        }
    }

    fn move_shortcut(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= self.shortcuts.all.len() {
            return;
        }
        let moved = self.change_shortcuts(
            |all| {
                let it = all.remove(from);
                all.insert(to.min(all.len()), it);
            },
            cx,
        );
        if moved {
            self.shortcuts.cursor = to;
            self.shortcuts.scroll.scroll_to_item(to);
        }
    }

    pub(super) fn fold_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.look.hides_shortcuts = !self.look.hides_shortcuts;
        self.save_look();
        cx.notify();
    }

    fn open_shortcut(&mut self, at: usize, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.shortcuts.all.get(at).cloned() else {
            return;
        };
        self.shortcuts.cursor = at;
        cx.notify();
        self.in_shell(window, cx, move |shell, window, cx| match to {
            Shortcut::Content(id) => {
                shell.open_content(id, None, how, Where::Main, window, cx);
            }
            Shortcut::Space(id) => {
                let space = id.to_string();
                shell.go(Screen::Wiki(WikiScreen::Space { space }), window, cx);
            }
            Shortcut::Address { url, .. } => {
                shell.follow_link(&Link::new(url.into(), false), how, window, cx);
            }
        });
    }

    fn open_shortcut_menu(
        &mut self,
        at: usize,
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        type Act = fn(&mut TreeView, usize, &mut Window, &mut Context<TreeView>);
        let Some(it) = self.shortcuts.all.get(at) else {
            return;
        };
        self.shortcuts.cursor = at;
        // The menu gives the keyboard back to what had it.
        self.shortcuts.focus.focus(window, cx);
        let is_address = matches!(it, Shortcut::Address { .. });
        let is_content = matches!(it, Shortcut::Content(_));
        let last = self.shortcuts.all.len() - 1;
        let all: [(bool, &str, IconName, Act); 6] = [
            (
                true,
                "Open",
                IconName::ArrowRight,
                |tree, at, window, cx| {
                    tree.open_shortcut(at, How::Here, window, cx);
                },
            ),
            (
                is_content,
                "Open in side panel",
                IconName::PanelRight,
                |tree, at, window, cx| tree.open_shortcut(at, How::Side, window, cx),
            ),
            (
                is_address,
                "Edit shortcut",
                IconName::Pencil,
                |tree, at, window, cx| tree.edit_shortcut(Some(at), window, cx),
            ),
            (at > 0, "Move up", IconName::ArrowUp, |tree, at, _, cx| {
                tree.move_shortcut(at, at - 1, cx);
            }),
            (
                at < last,
                "Move down",
                IconName::ArrowDown,
                |tree, at, _, cx| tree.move_shortcut(at, at + 1, cx),
            ),
            (
                true,
                "Remove from shortcuts",
                IconName::X,
                |tree, at, window, cx| tree.remove_shortcut(at, window, cx),
            ),
        ];
        let label = format!("Actions for {}", self.shortcuts.shown[at].name);
        let this = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let menu = menu.accessibility_label(label).min_w(px(200.));
            let menu = menu.label("Only you see your shortcuts");
            let all = all.into_iter().filter(|it| it.0);
            all.fold(menu, |menu, (_, name, icon, act)| {
                let this = this.clone();
                let line = PopupMenuItem::new(name).icon(icon);
                menu.item(line.on_click(move |_, window, cx| {
                    let this = this.clone();
                    // The menu gives the keyboard back first.
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |this, cx| act(this, at, window, cx));
                    });
                }))
            })
        });
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.open_menu_at(place, menu, window, cx);
        });
        cx.notify();
    }

    fn on_shortcut_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let is_plain = !(held.control || held.alt || held.platform);
        if self.shortcuts.all.is_empty() || !(is_plain || key == "enter") {
            return;
        }
        let (at, last) = (self.shortcuts.cursor, self.shortcuts.all.len() - 1);
        let to = match key {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                cx.stop_propagation();
                return self.open_shortcut(at, How::of(held, cx), window, cx);
            }
            "delete" => {
                cx.stop_propagation();
                return self.remove_shortcut(at, window, cx);
            }
            "menu" => return self.shortcut_menu_with_key(at, window, cx),
            "f10" if held.shift => return self.shortcut_menu_with_key(at, window, cx),
            _ => return,
        };
        cx.stop_propagation();
        self.shortcuts.cursor = to;
        self.shortcuts.scroll.scroll_to_item(to);
        cx.notify();
    }

    fn shortcut_menu_with_key(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let list = self.shortcuts.scroll.bounds();
        let row = self.shortcuts.scroll.bounds_for_item(at);
        let below = row.map_or(list.bottom(), |it| it.bottom().min(list.bottom()));
        self.open_shortcut_menu(at, point(list.left() + px(24.), below), window, cx);
    }

    /// The section above the tree. Nothing without any, because the menu of the space can add one.
    pub(super) fn shortcut_section(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.shortcuts.all.is_empty() {
            return None;
        }
        let has_keyboard = self.shortcuts.has_keyboard(window);
        // A quarter of what a low window has below the screens and the head of the space.
        let room = ((window.viewport_size().height - px(330.)) / ROW / 4.).floor() + 0.5;
        let room = ROW * room.clamp(2.5, MOST_IN_VIEW);
        let roles = cx.roles();
        let is_open = !self.look.hides_shortcuts;
        let (icon, word) = match is_open {
            true => (IconName::ChevronDown, "Hide shortcuts"),
            false => (IconName::ChevronRight, "Show shortcuts"),
        };
        let heading = Button::new("fold-shortcuts")
            .ghost()
            .xsmall()
            .flex_1()
            .justify_start()
            .accessibility_label(word)
            .child(
                // Full width, or the button puts it in its middle.
                h_flex()
                    .w_full()
                    .gap_1()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(Icon::new(icon).xsmall())
                    .child("Shortcuts"),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.fold_shortcuts(cx);
                if this.look.hides_shortcuts && this.shortcuts.focus.is_focused(window) {
                    this.focus_handle(cx).focus(window, cx);
                }
            }));
        let add = Button::new("add-shortcut")
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .tooltip("Add a shortcut")
            .accessibility_label("Add a shortcut")
            .on_click(cx.listener(|this, _, window, cx| this.edit_shortcut(None, window, cx)));
        let head = h_flex().px_2().gap_1().child(heading).child(add);
        let count = self.shortcuts.all.len();
        let rows = is_open.then(|| {
            let rows = (0..count).map(|at| self.shortcut_row(at, has_keyboard, cx));
            let rows: Vec<_> = rows.collect();
            div()
                .id("shortcuts")
                .role(Role::ListBox)
                .aria_label("Your shortcuts in this space")
                .key_context(LIST)
                .test_support()
                .track_focus(&self.shortcuts.focus)
                .on_key_down(cx.listener(Self::on_shortcut_key))
                .max_h(room)
                .overflow_y_scroll()
                .track_scroll(&self.shortcuts.scroll)
                .children(rows)
                .vertical_scrollbar(&self.shortcuts.scroll)
        });
        let section = v_flex().flex_shrink_0().pb_1().child(head).children(rows);
        Some(section.into_any_element())
    }

    fn shortcut_row(&self, at: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let shown = self.shortcuts.shown[at].clone();
        let is_here = at == self.shortcuts.cursor;
        let has_ring = has_keyboard && is_here;
        let icon = match &shown.emoji {
            Some(emoji) => div().text_sm().child(emoji.clone()).into_any_element(),
            None => Icon::new(shown.icon)
                .small()
                .text_color(roles.text_muted)
                .into_any_element(),
        };
        let more = Button::new(("shortcut-menu", at))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .tab_stop(false)
            .tooltip("More actions")
            .accessibility_label(format!("More actions for the shortcut {}", shown.name))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.shortcut_menu_with_key(at, window, cx);
            }));
        let more = unseen(div().flex_shrink_0().child(more)).group_hover("shortcut", seen);
        let is_in_hand = cx.has_active_drag() && self.shortcuts.moving == Some(at);
        let line = move |after: bool| BoxShadow {
            color: roles.accent_text,
            offset: point(px(0.), px(if after { -2. } else { 2. })),
            blur_radius: px(0.),
            spread_radius: px(0.),
            // Outside, the next row covers it.
            inset: true,
        };
        let held = Held {
            at,
            name: shown.name.clone(),
        };
        let this = cx.weak_entity();
        let row = h_flex()
            .size_full()
            .gap_1()
            .pl_1()
            .pr_1()
            .rounded(cx.theme().radius)
            .text_sm()
            .when(shown.is_gone, |row| row.text_color(roles.text_muted))
            .hover(|row| row.bg(roles.hover))
            .when(has_ring, |row| {
                row.bg(roles.chrome)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .child(h_flex().w_5().flex_shrink_0().justify_center().child(icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("shortcut", shown.name.clone())),
            )
            .child(more);
        div()
            .id(("shortcut", at))
            .role(Role::ListBoxOption)
            .aria_label(shown.name.clone())
            .aria_position_in_set(at)
            .aria_size_of_set(self.shortcuts.all.len())
            .when(has_ring, |row| row.aria_active_descendant())
            .test_support()
            .group("shortcut")
            .w_full()
            .h(ROW)
            .flex_shrink_0()
            .px_2()
            .py(px(1.))
            .when(is_in_hand, left_behind)
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.shortcuts.focus.focus(window, cx);
                // The second click of a double-click belongs to the first.
                if click.click_count() == 1 {
                    this.open_shortcut(at, How::of(click.modifiers(), cx), window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    this.open_shortcut_menu(at, press.position, window, cx);
                }),
            )
            .on_drag(held, move |held, _, _, cx| {
                let at = held.at;
                let _ = this.update(cx, |this, cx| this.pick_up_shortcut(at, cx));
                cx.new(|_| held.clone())
            })
            .drag_over::<Held>(move |style, held, _, _| match held.at == at {
                true => style,
                false => style.shadow(vec![line(held.at < at)]),
            })
            .on_drop(cx.listener(move |this, held: &Held, _, cx| {
                this.shortcuts.keys = None;
                this.move_shortcut(held.at, at, cx);
            }))
            .child(row)
            .into_any_element()
    }

    fn pick_up_shortcut(&mut self, at: usize, cx: &mut Context<Self>) {
        self.shortcuts.moving = Some(at);
        self.shortcuts.keys = Some(cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        }));
    }

    /// The dialog for a new one, or for the address at this place.
    pub(super) fn edit_shortcut(
        &mut self,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was = at.and_then(|at| self.shortcuts.all.get(at).cloned());
        let tree = cx.weak_entity();
        let form = cx.new(|cx| ShortcutForm::new(tree, self.space(), was.clone(), window, cx));
        let first = form.read(cx).url.clone();
        let title = match was {
            Some(_) => "Edit shortcut",
            None => "Add a shortcut",
        };
        // The main window can be drawing this now.
        window.defer(cx, move |window, cx| {
            window.open_dialog(cx, move |dialog, _, cx| {
                dialog
                    .bg(cx.roles().menu)
                    .title(title)
                    .entrance(DialogEntrance::None)
                    // A click next to it would throw away what someone typed.
                    .overlay_closable(false)
                    // Enter saves, and that closes it when nothing is wrong.
                    .on_ok(|_, _, _| false)
                    .w(px(440.))
                    .child(form.clone())
            });
            window.defer(cx, move |window, cx| {
                first.focus_handle(cx).focus(window, cx);
            });
        });
    }

    /// What this address is a shortcut to.
    fn shortcut_to(&self, url: String, name: String) -> Shortcut {
        let link = permalink::read(&url, &self.site);
        let found = self.copy.read(|store| {
            Ok(match &link {
                SiteLink::Content {
                    id,
                    anchor: None,
                    comment: None,
                    version: None,
                    ..
                } => store.content(*id)?.map(|it| Shortcut::Content(it.id)),
                SiteLink::WikiSpace {
                    key,
                    anchor: None,
                    comment: None,
                } => {
                    let all = store.spaces()?;
                    let space = all.iter().find(|it| it.key.eq_ignore_ascii_case(key));
                    space.map(|it| Shortcut::Space(it.id))
                }
                _ => None,
            })
        });
        // As an address it opens too.
        let found = found.ok().flatten().flatten();
        found.unwrap_or(Shortcut::Address { url, name })
    }
}

struct ShortcutForm {
    tree: WeakEntity<TreeView>,
    space: Option<u64>,
    /// The one that is being changed.
    was: Option<Shortcut>,
    url: Entity<InputState>,
    name: Entity<InputState>,
    problem: Option<SharedString>,
    _typing: [Subscription; 2],
}

impl ShortcutForm {
    fn new(
        tree: WeakEntity<TreeView>,
        space: Option<u64>,
        was: Option<Shortcut>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ShortcutForm {
        let (url, name) = match &was {
            Some(Shortcut::Address { url, name }) => (url.clone(), name.clone()),
            _ => Default::default(),
        };
        let mut input = |hint: &'static str, value: String| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(value)
            })
        };
        let url = input("Paste the link of a page or space, or any address", url);
        let name = input("Optional", name);
        let typing = [&url, &name].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut Self, input, event, window, cx| match event {
                    // What is wrong is about the address.
                    InputEvent::Change if *input == this.url && this.problem.take().is_some() => {
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                },
            )
        });
        ShortcutForm {
            tree,
            space,
            was,
            url,
            name,
            problem: None,
            _typing: typing,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = address(&self.url.read(cx).value());
        let name = self.name.read(cx).value();
        let name: String = name.trim().chars().take(LONGEST).collect();
        let is_web = ["http://", "https://"].iter().any(|it| {
            let start = url.get(..it.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(it))
        });
        if !is_web || !is_address(&url) {
            self.problem = Some(NO_ADDRESS.into());
            self.url.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        let (space, was) = (self.space, self.was.clone());
        let is_done = self.tree.update(cx, |tree, cx| {
            // Behind the dialog another space can have opened.
            if tree.space() != space {
                let text = "Another space opened, so nothing was added.";
                tree.say(Notification::warning(text), cx);
                return true;
            }
            let new = tree.shortcut_to(url, name);
            let at = was.and_then(|was| tree.shortcuts.all.iter().position(|it| *it == was));
            match at {
                Some(at) => {
                    let is_same = tree.shortcuts.all[at] == new;
                    if !is_same && tree.shortcuts.all.contains(&new) {
                        tree.say(Notification::info("This is a shortcut already"), cx);
                        return true;
                    }
                    tree.change_shortcuts(|all| all[at] = new, cx)
                }
                None => tree.add_shortcut(new, cx),
            }
        });
        // What was typed stays when it couldn't be saved.
        if is_done.unwrap_or(true) {
            window.close_dialog(cx);
        }
    }
}

impl Render for ShortcutForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let muted = |text: &'static str| {
            div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text)
        };
        let said = match &self.problem {
            Some(problem) => format!("Address, {problem}"),
            None => "Address".into(),
        };
        let url = Input::new(&self.url)
            .id("shortcut-address")
            .aria_label(said);
        let is_focused = self.url.focus_handle(cx).is_focused(window);
        let url = match self.problem.is_some() {
            true => wrong(url, is_focused, cx).into_any_element(),
            false => url.into_any_element(),
        };
        let name = Input::new(&self.name)
            .id("shortcut-name")
            .aria_label("Name, only for addresses outside Confluence");
        let send = match self.was {
            Some(_) => "Save",
            None => "Add",
        };
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Address"))
                    .child(url)
                    // Both take one line, so nothing moves.
                    .child(match self.problem.clone() {
                        Some(it) => problem(it, cx).into_any_element(),
                        None => muted("Only you see your shortcuts, on this computer.")
                            .into_any_element(),
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Name"))
                    .child(name)
                    .child(muted("A page or space keeps its own title.")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-shortcut")
                            .ghost()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-shortcut")
                            .primary()
                            .label(send)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

/// For the page that someone reads, and the dialog.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let is_here = shell.screens.side() == super::side::Side::Confluence;
    let tree = shell.wiki.tree.as_ref().filter(|_| is_here);
    let Some(tree) = tree.map(|it| it.read(cx)).filter(|it| it.space().is_some()) else {
        return Vec::new();
    };
    let mut all = vec![Command {
        name: "Add a shortcut to this space".into(),
        icon: IconName::Bookmark,
        keys: None,
        run: |shell, window, cx| {
            shell.with_tree(window, cx, |tree, window, cx| {
                tree.edit_shortcut(None, window, cx);
            });
        },
    }];
    let page = shell.open_page().map(|it| it.read(cx).id);
    if let Some(id) = page.filter(|id| tree.has_content(*id)) {
        all.push(match tree.shortcuts.has(id) {
            true => Command {
                name: "Remove this page from the shortcuts".into(),
                icon: IconName::Bookmark,
                keys: None,
                run: |shell, window, cx| {
                    let Some(id) = shell.open_page().map(|it| it.read(cx).id) else {
                        return;
                    };
                    shell.with_tree(window, cx, move |tree, window, cx| {
                        tree.remove_content_shortcut(id, window, cx);
                    });
                },
            },
            false => Command {
                name: "Add this page to the shortcuts".into(),
                icon: IconName::Bookmark,
                keys: None,
                run: |shell, window, cx| {
                    let Some(id) = shell.open_page().map(|it| it.read(cx).id) else {
                        return;
                    };
                    shell.with_tree(window, cx, move |tree, _, cx| {
                        let _ = tree.add_shortcut(Shortcut::Content(id), cx);
                    });
                },
            },
        });
    }
    all
}
