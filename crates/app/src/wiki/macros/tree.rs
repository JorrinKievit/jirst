//! A content tree in a page, which opens and closes.

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, Pixels, Point, Role, SharedString, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::macros::{Pages, Row, SearchBox, Shows};

use super::{MacroView, Ready, lists::spoken, search::Among};
use crate::{
    panel::rich_text::{Open, with_keys_elsewhere, with_menu_at_pointer},
    shortcuts,
    theme::{ActiveRoles, inner_ring},
    ui::{LONG_NAME, if_long},
    wiki::{
        links::{How, look_of},
        tree::letters,
    },
};

/// The page draws a macro whole, so a tree with everything open shows this many at first.
const MOST: usize = 300;

/// What someone did with a tree.
pub struct TreePart {
    focus: FocusHandle,
    /// Opened or closed by hand, where the macro says otherwise.
    turned: HashSet<u64>,
    /// Everything is open, or closed, but for those.
    all: Option<bool>,
    /// What the keyboard is on.
    cursor: Option<u64>,
    /// The cursor has to come into view.
    comes: bool,
    most: usize,
    /// What shows, until something opens or closes.
    lines: Option<(Rc<Ready>, Rc<[Line]>)>,
    /// All that is in it, for the search box.
    ids: Option<(Rc<Ready>, Arc<HashSet<u64>>)>,
    /// Where the row of the cursor is, for its menu.
    cursor_at: Rc<Cell<Point<Pixels>>>,
}

impl TreePart {
    pub fn new(cx: &mut App) -> TreePart {
        TreePart {
            focus: cx.focus_handle().tab_stop(true),
            turned: HashSet::new(),
            all: None,
            cursor: None,
            comes: false,
            most: MOST,
            lines: None,
            ids: None,
            cursor_at: Rc::default(),
        }
    }

    /// The macro is another one now.
    pub fn start_again(&mut self) {
        self.turned.clear();
        (self.all, self.most, self.lines) = (None, MOST, None);
    }

    fn is_open(&self, row: &Row, open: usize) -> bool {
        // The first number of levels counts from the top, and 1 shows only the top.
        let first = self.all.unwrap_or(row.level + 1 < open);
        first != self.turned.contains(&row.id)
    }

    fn turn(&mut self, id: u64) {
        self.lines = None;
        if !self.turned.remove(&id) {
            self.turned.insert(id);
        }
    }
}

/// A row that shows, with whether something is below it and whether that shows.
#[derive(Clone, Copy)]
struct Line {
    /// In the list of all rows.
    at: usize,
    has_more: bool,
    is_open: bool,
    /// The how manieth it is of those next to it, and how many there are.
    place: (usize, usize),
}

/// The how manieth each row is of those with the same one above it, and how many those are.
fn places(rows: &[Row]) -> Vec<(usize, usize)> {
    let mut all = vec![(0, 0); rows.len()];
    // The rows of each level that are next to each other, so far.
    let mut open: Vec<Vec<usize>> = Vec::new();
    let mut close = |group: Vec<usize>| {
        let count = group.len();
        for (nth, at) in group.into_iter().enumerate() {
            all[at] = (nth + 1, count);
        }
    };
    for (at, row) in rows.iter().enumerate() {
        while open.len() > row.level + 1 {
            open.pop().into_iter().for_each(&mut close);
        }
        open.resize(row.level + 1, Vec::new());
        open[row.level].push(at);
    }
    open.into_iter().for_each(close);
    all
}

fn lines(rows: &[Row], open: usize, part: &TreePart) -> Vec<Line> {
    let mut all = Vec::new();
    let places = places(rows);
    // Below this level nothing shows, because something above it is closed.
    let mut closed_at: Option<usize> = None;
    for (at, row) in rows.iter().enumerate() {
        if closed_at.is_some_and(|level| row.level > level) {
            continue;
        }
        let has_more = rows.get(at + 1).is_some_and(|it| it.level > row.level);
        let is_open = has_more && part.is_open(row, open);
        closed_at = (has_more && !is_open).then_some(row.level);
        all.push(Line {
            at,
            has_more,
            is_open,
            place: places[at],
        });
    }
    all
}

impl MacroView {
    fn press_in_tree(
        &mut self,
        event: &KeyDownEvent,
        rows: &[(u64, usize, SharedString, bool, bool)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let last = rows.len().saturating_sub(1);
        let cursor = self.tree.cursor;
        let now = rows.iter().position(|it| Some(it.0) == cursor).unwrap_or(0);
        let Some((id, level, address, has_more, is_open)) = rows.get(now).cloned() else {
            return;
        };
        let keys = &event.keystroke;
        if keys.key == "enter" {
            self.open_row(&address, How::of(keys.modifiers, cx), window, cx);
            return cx.stop_propagation();
        }
        if keys.modifiers.modified() {
            return;
        }
        let to = match keys.key.as_str() {
            "down" => (now + 1).min(last),
            "up" => now.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "right" if has_more && !is_open => {
                self.tree.turn(id);
                now
            }
            "right" if has_more => (now + 1).min(last),
            "left" if is_open => {
                self.tree.turn(id);
                now
            }
            "left" => rows[..now]
                .iter()
                .rposition(|it| it.1 < level)
                .unwrap_or(now),
            "right" => now,
            _ => return,
        };
        self.tree.cursor = Some(rows[to].0);
        self.tree.comes = true;
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn open_row(
        &self,
        address: &SharedString,
        how: How,
        window: &mut Window,
        cx: &mut App,
    ) {
        let to = Open::Link(address.clone());
        match how.beside().zip(self.around.beside.as_ref()) {
            Some((how, beside)) => beside(&to, how, window, cx),
            None => (self.around.open)(&to, window, cx),
        }
    }

    pub(super) fn draw_tree(
        &mut self,
        of: &Rc<Ready>,
        pages: &Pages,
        open: usize,
        (search, all): (bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let radius = cx.theme().radius;
        let here = self.works.read(cx).page;
        let known = self.tree.lines.as_ref().filter(|it| Rc::ptr_eq(&it.0, of));
        let shown = match known {
            Some((_, lines)) => lines.clone(),
            None => {
                let lines: Rc<[Line]> = lines(&pages.rows, open, &self.tree).into();
                self.tree.lines = Some((of.clone(), lines.clone()));
                lines
            }
        };
        let first_hidden = shown.get(self.tree.most).map(|it| pages.rows[it.at].id);
        let hidden = shown.len().saturating_sub(self.tree.most);
        let shown = &shown[..shown.len() - hidden];
        let is_here = |id: Option<u64>| shown.iter().any(|it| Some(pages.rows[it.at].id) == id);
        if !is_here(self.tree.cursor) {
            // The page itself, or what it was closed into.
            self.tree.cursor = match is_here(Some(here)) {
                true => Some(here),
                false => shown.first().map(|it| pages.rows[it.at].id),
            };
        }
        let has_keyboard = self.tree.focus.is_focused(window) && window.last_input_was_keyboard();
        let comes = std::mem::take(&mut self.tree.comes);
        let for_keys: Vec<_> = shown
            .iter()
            .map(|it| {
                let row = &pages.rows[it.at];
                let address = SharedString::from(row.address.clone());
                (row.id, row.level, address, it.has_more, it.is_open)
            })
            .collect();
        let rows = shown.iter().map(|line| {
            let row = &pages.rows[line.at];
            let (id, address) = (row.id, SharedString::from(row.address.clone()));
            let is_here = id == here;
            let is_cursor = self.tree.cursor == Some(id);
            let (icon, kind) = look_of(row.kind, row.live);
            let title = SharedString::from(row.title.clone());
            let emoji = row.emoji.as_deref().and_then(letters);
            let mark = match emoji {
                Some(emoji) => div().child(emoji).into_any_element(),
                None => Icon::new(icon)
                    .size_3p5()
                    .text_color(roles.text_muted)
                    .into_any_element(),
            };
            let ((nth, count), level) = (line.place, row.level + 1);
            let kind = kind.to_lowercase();
            let mut said = format!("{title}, {kind}, level {level}, {nth} of {count}");
            if is_here {
                said += ", you are here";
            }
            let chevron = line.has_more.then(|| {
                let (icon, label) = match line.is_open {
                    true => (IconName::ChevronDown, "Close"),
                    false => (IconName::ChevronRight, "Open"),
                };
                div()
                    .id(("turn", id))
                    .aria_label(format!("{label} {title}"))
                    .test_support()
                    .size_5()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius)
                    .hover(|it| it.bg(roles.pressed))
                    .child(Icon::new(icon).size_3p5().text_color(roles.text_muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.tree.cursor = Some(id);
                        this.tree.turn(id);
                        cx.notify();
                    }))
            });
            let cursor_at = self.tree.cursor_at.clone();
            let to = Open::Link(address.clone());
            let find = (is_cursor && comes).then(|| {
                let come = |bounds, window: &mut Window, _: &mut App| {
                    window.request_autoscroll(bounds);
                };
                canvas(come, |_, _, _, _| ()).absolute().size_full()
            });
            let preview = self.preview(line.at, row, cx);
            let is_long = title.len() >= LONG_NAME;
            let tip = if_long(&title);
            let item = h_flex()
                .id(("tree-row", id))
                .on_prepaint(move |bounds, _, _| {
                    if is_cursor {
                        cursor_at.set(bounds.bottom_left());
                    }
                })
                .role(Role::TreeItem)
                .aria_label(said)
                .aria_selected(is_here)
                .when(line.has_more, |it| it.aria_expanded(line.is_open))
                .test_support()
                .relative()
                .min_h_7()
                .pl(px(row.level.min(10) as f32 * 20.))
                .pr_2()
                .gap_1p5()
                .rounded(radius)
                .cursor_pointer()
                .hover(|it| it.bg(roles.hover))
                .when(is_here, |it| {
                    // The tint alone says too little.
                    it.bg(roles.selected)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                })
                .when(has_keyboard && is_cursor, |it| {
                    it.shadow(vec![inner_ring(roles.accent_text, 2.)])
                        .aria_active_descendant()
                })
                .children(find)
                .child(div().size_5().flex_shrink_0().children(chevron))
                .child(mark)
                .child(div().min_w_0().truncate().child(title))
                .when(is_long, |it| {
                    it.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                })
                .on_click(
                    cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.tree.cursor = Some(id);
                        this.open_row(&address, How::of(event.modifiers(), cx), window, cx);
                    }),
                )
                .a11y_disabled(false);
            let below = preview.map(|it| {
                let left = row.level.min(10) as f32 * 20. + 48.;
                div().pl(px(left)).pb_1().child(it)
            });
            // Also on the excerpt, which is about this page.
            v_flex()
                .when_some(self.around.beside.clone(), |it, beside| {
                    with_menu_at_pointer(it, &to, beside)
                })
                .child(item)
                .children(below)
        });
        let rows: Vec<_> = rows.collect();
        let cursor = self.tree.cursor;
        let cursor = for_keys.iter().find(|it| Some(it.0) == cursor);
        let cursor = cursor.map(|it| Open::Link(it.2.clone()));
        let cursor_at = self.tree.cursor_at.clone();
        let tree = v_flex()
            .id("macro-tree")
            // The keyboard is on the tree and not on a row.
            .when_some(
                self.around.beside.clone().zip(cursor),
                |it, (beside, to)| with_keys_elsewhere(it, move || cursor_at.get(), &to, beside),
            )
            .role(Role::Tree)
            .aria_label(spoken(pages))
            .test_support()
            .key_context(shortcuts::LIST)
            .track_focus(&self.tree.focus)
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.press_in_tree(event, &for_keys, window, cx);
            }))
            .text_sm()
            .children(rows);
        let turn = |id: &'static str, label: &'static str, open: bool, cx: &Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tree.all = Some(open);
                    this.tree.turned.clear();
                    this.tree.lines = None;
                    cx.notify();
                }))
        };
        let buttons = all.then(|| {
            h_flex()
                .gap_1()
                .child(turn("expand-all", "Expand all", true, cx))
                .child(turn("collapse-all", "Collapse all", false, cx))
        });
        let longer = (hidden > 0).then(|| {
            let count = hidden.min(MOST);
            Button::new("tree-longer")
                .ghost()
                .small()
                .label(format!("Show {count} more"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tree.most += MOST;
                    // The button can go.
                    (this.tree.cursor, this.tree.comes) = (first_hidden, true);
                    this.tree.focus.focus(window, cx);
                    cx.notify();
                }))
        });
        let search = search.then(|| {
            let known = self.tree.ids.as_ref().filter(|it| Rc::ptr_eq(&it.0, of));
            let ids = match known {
                Some((_, ids)) => ids.clone(),
                None => {
                    let ids: HashSet<u64> = pages.rows.iter().map(|it| it.id).collect();
                    let ids = Arc::new(ids);
                    self.tree.ids = Some((of.clone(), ids.clone()));
                    ids
                }
            };
            let look = SearchBox {
                placeholder: "Search in this tree".into(),
                large: false,
                space: None,
                under: None,
                labels: Vec::new(),
                kind: None,
                shows: Shows::Nothing,
            };
            self.search_box(
                &look,
                "Search in this tree".into(),
                Among::These(ids),
                window,
                cx,
            )
        });
        v_flex()
            .gap_1p5()
            .children(search)
            .children(buttons)
            .child(tree)
            .children(longer.map(|it| h_flex().child(it)))
            .into_any_element()
    }
}
