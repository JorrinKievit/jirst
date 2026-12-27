//! What can be done with whole blocks of a page: the handle beside each of them and its menu, which
//! the keyboard has too. Dragging them is in [`super::columns`].

use std::iter;

use gpui_kit::{
    Anchor, AnyElement, ClickEvent, Context, IntoElement, MouseButton, MouseDownEvent, Pixels,
    Point, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{ActiveTheme, Icon, WindowExt as _, menu::PopupMenu, tooltip::Tooltip},
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Align, PanelKind, Width},
    editor::{Copied, Editor, Holder, Node, Refused, Selection, TextKind, To, Turn},
};

use super::{
    Command, Do, LINE, RichText, RichTextEvent, Wants, add_leaves,
    columns::{LAYOUTS, MovingBlocks, columns_menu},
    holds,
    insert::Adds,
    is_table, look,
};
use crate::{
    message::Notification,
    shortcuts::ShowShortcuts,
    theme::{ActiveRoles, seen, unseen},
};

/// The room beside a block for its handle, which is what a page keeps free at its edges.
const ROOM: Pixels = px(24.);
/// The handles of the rows of a table start here.
const OF_A_TABLE: Pixels = px(12.);
const PLUS: Pixels = px(20.);

/// What only the text of a page can do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PageAct {
    /// A command that has this key only on a page.
    Key(&'static Command),
    /// The menu of the selected blocks.
    Menu,
    /// One of [`TURNS`].
    Turn(usize),
    Copy,
    /// Puts a copy below them.
    Duplicate,
    Move {
        down: bool,
    },
    CopyLink,
    SaveAsTemplate,
    InsertBelow,
    Delete,
    /// One of [`LAYOUTS`].
    Layout(usize),
    AddColumn {
        right: bool,
    },
    RemoveColumn,
    LayoutWidth(Width),
    DeleteLayout,
    Small,
    Align(Align),
    Indent {
        more: bool,
    },
    Files,
    Macros,
    /// Opens the list with everything that can be inserted.
    Insert,
    Find,
    Shortcuts,
    /// Whether the buttons stay above the text.
    Pin,
}

pub(super) struct TurnTo {
    pub name: &'static str,
    icon: IconName,
    to: fn() -> Turn,
}

/// What blocks can become.
pub(super) static TURNS: [TurnTo; 15] = {
    const fn turn(name: &'static str, icon: IconName, to: fn() -> Turn) -> TurnTo {
        TurnTo { name, icon, to }
    }
    let numbers = || Turn::Into(Holder::Numbers { first: 1 });
    let expand = || {
        let title = String::new();
        Turn::Into(Holder::Expand { title })
    };
    [
        turn("Normal text", IconName::Pilcrow, || {
            Turn::Text(TextKind::Paragraph)
        }),
        turn("Heading 1", IconName::Heading1, || {
            Turn::Text(TextKind::Heading(1))
        }),
        turn("Heading 2", IconName::Heading2, || {
            Turn::Text(TextKind::Heading(2))
        }),
        turn("Heading 3", IconName::Heading3, || {
            Turn::Text(TextKind::Heading(3))
        }),
        turn("Heading 4", IconName::Heading4, || {
            Turn::Text(TextKind::Heading(4))
        }),
        turn("Heading 5", IconName::Heading5, || {
            Turn::Text(TextKind::Heading(5))
        }),
        turn("Heading 6", IconName::Heading6, || {
            Turn::Text(TextKind::Heading(6))
        }),
        turn("Bullet list", IconName::List, || {
            Turn::Into(Holder::Bullets)
        }),
        turn("Numbered list", IconName::ListOrdered, numbers),
        turn("Action item", IconName::SquareCheck, || {
            Turn::Into(Holder::Tasks)
        }),
        turn("Decision", IconName::Milestone, || {
            Turn::Into(Holder::Decisions)
        }),
        turn("Quote", IconName::TextQuote, || Turn::Into(Holder::Quote)),
        turn("Code block", IconName::Code, || {
            Turn::Text(TextKind::Code { language: None })
        }),
        turn("Info panel", IconName::Info, || {
            Turn::Into(Holder::Panel(PanelKind::Info))
        }),
        turn("Expand", IconName::ChevronsUpDown, expand),
    ]
};

/// What people turn a block like this into most.
fn suggested(node: Option<&Node>) -> &'static [&'static str] {
    match node {
        Some(Node::Text(it)) => match it.kind {
            TextKind::Heading(_) => &["Normal text", "Heading 1", "Heading 2", "Heading 3"],
            TextKind::Paragraph => &["Info panel", "Heading 1", "Heading 2", "Bullet list"],
            _ => &["Normal text"],
        },
        Some(Node::Holder(it)) => match it.kind {
            Holder::Bullets => &["Action item", "Numbered list"],
            Holder::Numbers { .. } => &["Action item", "Bullet list"],
            Holder::Tasks | Holder::Decisions => &["Bullet list", "Numbered list"],
            _ => &["Normal text"],
        },
        _ => &[],
    }
}

fn why(refused: Refused) -> &'static str {
    match refused {
        Refused::Nothing => "Put the caret in a block first.",
        Refused::Edge => "There is nothing further that way.",
        Refused::Columns => "There can be two to five columns next to each other.",
        Refused::TooDeep => "That would be too many blocks in each other.",
        Refused::WouldLose => "Something in it can't be in such a block.",
        Refused::NotAllowed | Refused::MergedCells => {
            "Confluence doesn't allow that in this place, or with these blocks."
        }
    }
}

/// What the menu goes by.
struct OfBlocks {
    first: Vec<usize>,
    others: Vec<usize>,
    can_have_columns: bool,
    can_move: [bool; 2],
    can_be_template: bool,
    columns: Option<(Vec<f32>, Width)>,
    count: usize,
}

fn items(
    menu: PopupMenu,
    of: OfBlocks,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let act = |act| Box::new(Do(Command::Page(act)));
    let has_turns = of.can_have_columns || !of.first.is_empty() || !of.others.is_empty();
    let delete = match of.count {
        1 => "Delete".to_string(),
        count => format!("Delete {count} blocks"),
    };
    let menu = match has_turns {
        true => {
            let (first, others, lays) = (of.first, of.others, of.can_have_columns);
            menu.submenu("Turn into", window, cx, move |menu, _, _| {
                let add = |menu: PopupMenu, all: &[usize]| {
                    all.iter().fold(menu, |menu, at| {
                        let TurnTo { name, icon, .. } = &TURNS[*at];
                        menu.menu_with_icon(*name, *icon, act(PageAct::Turn(*at)))
                    })
                };
                let menu = menu.scrollable(true).max_h(px(420.));
                let menu = match first.is_empty() {
                    true => menu,
                    false => add(menu.label("Suggested"), &first).separator(),
                };
                add(menu, &others).when(lays, |menu| {
                    let columns = IconName::Columns2;
                    menu.menu_with_icon("Columns", columns, act(PageAct::Layout(0)))
                })
            })
        }
        false => menu.menu_with_disabled("Turn into", act(PageAct::Menu), true),
    };
    let menu = match of.columns {
        Some((now, width)) => menu.submenu("Columns", window, cx, move |menu, _, _| {
            columns_menu(menu, Some(&now), width)
        }),
        None => menu,
    };
    let [up, down] = of.can_move;
    menu.separator()
        .menu("Insert below", act(PageAct::InsertBelow))
        .menu("Copy", act(PageAct::Copy))
        .menu("Duplicate", act(PageAct::Duplicate))
        .menu("Copy link", act(PageAct::CopyLink))
        .menu_with_disabled(
            "Save as template",
            act(PageAct::SaveAsTemplate),
            !of.can_be_template,
        )
        .separator()
        .menu_with_disabled("Move up", act(PageAct::Move { down: false }), !up)
        .menu_with_disabled("Move down", act(PageAct::Move { down: true }), !down)
        .separator()
        .menu(delete, act(PageAct::Delete))
}

impl RichText {
    /// Everything of a page goes through here: menus, buttons and keys.
    pub(super) fn run_on_page(
        &mut self,
        act: PageAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_on_page() {
            return cx.propagate();
        }
        let blocks = self.blocks_here();
        let done = match act {
            PageAct::Key(command) => return self.run(command, window, cx),
            PageAct::Menu => return self.open_block_menu(None, window, cx),
            PageAct::Turn(at) => {
                let to = (TURNS[at].to)();
                self.change_page(window, cx, |it| it.turn_into(&blocks, to))
            }
            PageAct::Copy => {
                self.choose_blocks(&blocks, window, cx);
                if self.editor.are_blank(&blocks) {
                    let words = "There is nothing in this block to copy.";
                    return window.push_notification(Notification::warning(words), cx);
                }
                return self.put_on_clipboard(self.editor.copy_blocks(&blocks), cx);
            }
            PageAct::Duplicate => self.change_page(window, cx, |it| it.copy_block(&blocks)),
            PageAct::Move { down } => {
                let to = if down { To::Down } else { To::Up };
                self.change_page(window, cx, |it| it.move_block(&blocks, to))
            }
            PageAct::CopyLink => {
                let heading = self.heading_of(&blocks);
                return cx.emit(RichTextEvent::Wants(Wants::CopyLink { heading }));
            }
            PageAct::SaveAsTemplate => {
                self.choose_blocks(&blocks, window, cx);
                let copied = self.editor.copy_blocks(&blocks);
                return self.name_template(Some(copied), window, cx);
            }
            PageAct::InsertBelow => return self.insert_below(&blocks, window, cx),
            PageAct::Delete => self.delete_or_ask(blocks, window, cx),
            PageAct::DeleteLayout => {
                let layout = self.editor.layout_here().into_iter().collect();
                self.delete_or_ask(layout, window, cx)
            }
            PageAct::Layout(at) => {
                let widths = LAYOUTS[at].widths;
                self.change_page(window, cx, |it| it.set_layout(widths))
            }
            PageAct::AddColumn { right } => self.change_page(window, cx, |it| it.add_column(right)),
            PageAct::RemoveColumn => self.change_page(window, cx, |it| it.remove_column()),
            PageAct::LayoutWidth(to) => match self.editor.layout_here() {
                Some(key) => self.change_page(window, cx, |it| it.set_width(key, to, None)),
                None => Err(Refused::Nothing),
            },
            PageAct::Small => {
                let is_small = self.look_here().small;
                self.change_page(window, cx, |it| it.set_small(!is_small))
            }
            PageAct::Align(to) => self.change_page(window, cx, |it| it.set_align(to)),
            PageAct::Indent { more } => self.change_page(window, cx, |it| it.indent(more)),
            PageAct::Files => return self.add(&Adds::Files, None, window, cx),
            PageAct::Macros => return self.open_macros(window, cx),
            PageAct::Insert => return self.add(&Adds::Any, None, window, cx),
            PageAct::Find => return self.open_find(window, cx),
            PageAct::Shortcuts => {
                return window.dispatch_action(Box::new(ShowShortcuts), cx);
            }
            PageAct::Pin => return self.turn_pin(window, cx),
        };
        if let Err(refused) = done {
            window.push_notification(Notification::warning(why(refused)), cx);
        }
    }

    /// Asks about the charts that would have no table any more.
    fn delete_or_ask(
        &mut self,
        blocks: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Refused> {
        let charts = self.editor.charts_left_by(&blocks);
        if charts.is_empty() {
            return self.change_page(window, cx, |it| it.delete_blocks(&blocks, &[]));
        }
        let (title, button) = match blocks[..] {
            [one] if self.table_node(one).is_some() => ("Delete the table?", "Delete table"),
            _ => ("Delete this, with the table in it?", "Delete"),
        };
        let count = charts.len();
        let delete = move |it: &mut Editor, with_charts| {
            let charts = if with_charts { &charts[..] } else { &[] };
            it.delete_blocks(&blocks, charts)
        };
        self.ask_about_charts(title, button, count, delete, window, cx);
        Ok(())
    }

    /// The blocks that the selection is in. All of the text in a layout with one column is
    /// selected for the layout and for its blocks, so what the handle chose counts as long as the
    /// selection stays the same.
    pub(super) fn blocks_here(&self) -> Vec<u64> {
        match self.picked_block() {
            Some(block) => vec![block],
            None => self.editor.selected_blocks(),
        }
    }

    pub(super) fn picked_block(&self) -> Option<u64> {
        let (at, block) = self.picked?;
        let is_here = at == self.editor.selection() && self.block_node(block).is_some();
        is_here.then_some(block)
    }

    /// What is selected, with what is around it when a handle selected all of a block.
    pub(super) fn copied(&self) -> Copied {
        let picked = self.picked_block().map(|it| [it]);
        match picked.filter(|it| !self.editor.are_blank(it)) {
            Some(block) => self.editor.copy_blocks(&block),
            None => self.editor.copy(),
        }
    }

    /// Selects them as a whole. What is in view stays there.
    pub(super) fn choose_blocks(
        &mut self,
        blocks: &[u64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.select_blocks(blocks);
        let Selection { anchor, head } = self.editor.selection();
        self.popup = None;
        self.select(anchor, head, false, window, cx);
        self.picked = match *blocks {
            [one] => Some((self.editor.selection(), one)),
            _ => None,
        };
        self.reveal = false;
    }

    /// Which heading of the page is in the first of these blocks, or is the nearest one above it.
    fn heading_of(&self, blocks: &[u64]) -> Option<usize> {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        let first = self.block_node(*blocks.first()?)?;
        let is_in = |at: usize| leaves.get(at).is_some_and(|it| holds(first, it.key()));
        let start = (0..leaves.len()).find(|at| is_in(*at))?;
        let place = |key: u64| leaves.iter().position(|it| it.key() == key);
        let headings = self.editor.headings();
        let mut places = headings.iter().map(|it| (place(it.text), it.nth));
        let own = places.clone().find(|(at, _)| at.is_some_and(is_in));
        let above = || places.rfind(|(at, _)| at.is_some_and(|at| at < start));
        own.or_else(above).map(|(_, nth)| nth)
    }

    /// The list with everything to insert, on a line of its own below these blocks.
    fn insert_below(&mut self, blocks: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = blocks.last() else {
            return;
        };
        let last = *last;
        let done = self.change_page(window, cx, |it| it.add_line_below(last));
        match done {
            Ok(()) => self.add(&Adds::Any, None, window, cx),
            Err(refused) => {
                window.push_notification(Notification::warning(why(refused)), cx);
            }
        }
    }

    /// With its corner at a point, or beside the first block for who uses the keyboard.
    fn open_block_menu(
        &mut self,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = self.blocks_here();
        let Some(first) = blocks.first() else {
            return;
        };
        let at = at.or_else(|| {
            let places = self.places.borrow();
            let bounds = places.blocks.get(first)?;
            let top = bounds
                .top()
                .max(self.list.viewport_bounds().top() + self.free);
            Some(point(bounds.left(), top + LINE))
        });
        let at = at.or_else(|| self.last_caret.map(|it| it.bottom_left()));
        let Some(at) = at else {
            return;
        };
        let turns = 0..TURNS.len();
        let mut turns: Vec<_> = turns
            .filter(|at| self.editor.can_turn(&blocks, &(TURNS[*at].to)()))
            .collect();
        let suggested = suggested(self.block_node(*first));
        let find = |name: &&str| turns.iter().position(|at| TURNS[*at].name == *name);
        let mut top: Vec<_> = suggested
            .iter()
            .filter_map(find)
            .map(|it| turns[it])
            .collect();
        // One of each kind is a list that nobody has to search.
        if turns.len() < 6 {
            top.clear();
        }
        turns.retain(|it| !top.contains(it));
        let columns = self.columns_state();
        let of = OfBlocks {
            can_have_columns: columns.is_none() && self.editor.can_have_layout(LAYOUTS[0].widths),
            first: top,
            others: turns,
            can_move: [To::Up, To::Down].map(|to| self.editor.can_move(&blocks, to)),
            can_be_template: self.can_be_template(cx) && !self.editor.are_blank(&blocks),
            columns,
            count: blocks.len(),
        };
        self.is_typing = false;
        self.close_suggestions();
        self.open_menu(
            (at, Anchor::TopLeft),
            window,
            cx,
            move |menu, window, cx| items(menu, of, window, cx),
        );
    }

    /// One of the outermost blocks, or a block in a column.
    pub(super) fn block_node(&self, key: u64) -> Option<&Node> {
        let nodes = self.editor.nodes().iter();
        let in_columns = nodes.clone().filter(|it| is_layout(it));
        let in_columns = in_columns.flat_map(Node::children).flat_map(Node::children);
        nodes.chain(in_columns).find(|it| it.key() == key)
    }

    fn press_block(
        &mut self,
        key: u64,
        extends: bool,
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let mut blocks = self.blocks_here();
        if extends {
            blocks.push(key);
        } else if !(self.has_selection() && blocks.contains(&key)) {
            blocks = vec![key];
        }
        self.choose_blocks(&blocks, window, cx);
        if !extends {
            self.open_block_menu(Some(place), window, cx);
        }
    }

    /// What stands beside a block of a page, and remembers where it is. `gap` is the room above it.
    /// One in a column has the room between the columns.
    pub(super) fn beside(
        &self,
        node: &Node,
        gap: Pixels,
        is_outer: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let key = node.key();
        let places = self.places.clone();
        let place = canvas(
            move |bounds, _, _| _ = places.borrow_mut().blocks.insert(key, bounds),
            |_, (), _, _| (),
        );
        let place = place.absolute().top(gap).left_0().right_0().bottom_0();
        let handle = div().absolute().child(self.handle_of(node, cx));
        let handle = match (is_layout(node), is_table(node)) {
            // The first block in it has the place at the left.
            (true, _) => handle
                .top(gap - px(14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center(),
            (_, true) => handle.top(gap).left(-ROOM).w(ROOM - OF_A_TABLE),
            _ => handle
                .top(gap + look::marker_top(Some(node)))
                .left(-ROOM)
                .w(ROOM),
        };
        let plus = (is_outer && !is_layout(node)).then(|| {
            let plus = self.plus_of(node, cx);
            div()
                .absolute()
                .top(gap + look::marker_top(Some(node)))
                .left(-ROOM - PLUS)
                .w(PLUS)
                .child(plus)
                .into_any_element()
        });
        iter::once(place.into_any_element())
            .chain([handle.into_any_element()])
            .chain(plus)
            .collect()
    }

    fn handle_of(&self, node: &Node, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = node.key();
        let is_chosen = self.chosen_blocks.contains(&key);
        // Out of the way of who types.
        let shows = is_chosen && !self.is_typing;
        let blocks = match is_chosen && self.has_selection() {
            true => self.chosen_blocks.clone(),
            false => vec![key],
        };
        let name = match blocks.len() {
            1 => name_of(node),
            count => format!("{count} blocks").into(),
        };
        let moving = MovingBlocks {
            blocks,
            name: name.clone(),
        };
        let view = cx.weak_entity();
        let icon = match is_layout(node) {
            true => IconName::GripHorizontal,
            false => IconName::GripVertical,
        };
        div()
            .id(("block-handle", key))
            .role(Role::Button)
            .aria_label(format!("Menu of the block {name}"))
            .aria_selected(is_chosen)
            .map(|it| match is_layout(node) {
                true => it.w_8().h_3(),
                false => it.w_full().h(LINE),
            })
            .flex()
            .items_center()
            .justify_center()
            .rounded(cx.theme().radius)
            .text_color(cx.roles().text_muted)
            .when(!shows, |it| unseen(it).group_hover(group(key), seen))
            .hover(|it| seen(it).bg(cx.roles().hover))
            .cursor_pointer()
            .occlude()
            .child(Icon::new(icon).size_3p5())
            .tooltip(|window, cx| {
                let hint = "Press for its menu, or drag it. Shift selects more";
                Tooltip::new(hint).build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let extends = event.modifiers().shift;
                this.press_block(key, extends, event.position(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_block(key, false, event.position, window, cx);
                }),
            )
            .on_drag(moving, move |moving, _, _, cx| {
                let _ = view.update(cx, |this, cx| this.pick_up_blocks(cx));
                cx.new(|_| moving.clone())
            })
            .test_support()
    }

    fn plus_of(&self, node: &Node, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = node.key();
        unseen(div())
            .id(("insert-below", key))
            .role(Role::Button)
            .aria_label("Insert below")
            .w_full()
            .h(LINE)
            .flex()
            .items_center()
            .justify_center()
            .rounded(cx.theme().radius)
            .text_color(cx.roles().text_muted)
            .group_hover(group(key), seen)
            .hover(|it| seen(it).bg(cx.roles().hover))
            .cursor_pointer()
            .occlude()
            .child(Icon::new(IconName::Plus).size_3p5())
            .tooltip(|window, cx| Tooltip::new("Insert below").build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.insert_below(&[key], window, cx);
            }))
            .test_support()
    }

    /// Where Tab makes a step from the edge: at the start of a text, or with several of them
    /// selected. Elsewhere it goes to the next field.
    pub(super) fn tab_indents(&self, back: bool) -> bool {
        let Selection { anchor, head } = self.editor.selection();
        let is_at_start = anchor == head && head.at == 0;
        self.is_on_page()
            && match back {
                true => self.look_here().indent > 0,
                false => is_at_start || anchor.text != head.text,
            }
    }

    /// Of the text with the caret.
    pub(super) fn look_here(&self) -> jirst_core::adf::Look {
        match self.around().last() {
            Some(Node::Text(it)) => it.look(),
            _ => Default::default(),
        }
    }
}

/// The part of a page that shows the handle of a block when the mouse is on it.
pub(super) fn group(key: u64) -> SharedString {
    format!("block-{key}").into()
}

pub(super) fn is_layout(node: &Node) -> bool {
    node.kind() == Some(&Holder::Layout)
}

/// Its first words, for who drags it and for screen readers.
fn name_of(node: &Node) -> SharedString {
    const MOST: usize = 40;
    let mut leaves = Vec::new();
    add_leaves(std::slice::from_ref(node), &mut leaves);
    let words = leaves.iter().find_map(|it| match it {
        Node::Text(it) => Some(it.line.words()).filter(|it| !it.trim().is_empty()),
        _ => None,
    });
    let words = words.unwrap_or_else(|| "without words".into());
    let words = words.trim().replace('\n', " ");
    match words.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}…", &words[..at]).into(),
        None => words.into(),
    }
}
