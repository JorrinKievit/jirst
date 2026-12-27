//! Draws the blocks of a document. The boxes are those of the panel.

use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, ElementId, Entity, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Role, SharedString, Stateful, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::Scrollbar,
        tooltip::Tooltip,
        v_flex,
    },
    div, fill,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Inline, Macro},
    editor::{Act, Holder, HolderNode, Node, Spot, TextKind, TextNode, Whole, WholeNode},
};
use serde_json::Value;

use super::{
    RichText,
    block_menu::group,
    element::{Leaf, LeafText, Marked, Places},
    look::{self, gap, marker_top, text_style},
    macros,
};
use crate::{
    panel::rich_text::{
        self, BETWEEN, COLUMNS_FROM, DEEPEST, ITEM_GAP, code, indent, marker, panel, quote, shares,
        variable_of,
    },
    theme::{ActiveRoles, seen, selection, unseen},
    ui::{LONG_NAME, READING, title},
};

/// The height of a line of text.
const LINE: Pixels = px(14. * READING);

/// Where in the document the blocks are that are drawn now.
#[derive(Clone, Copy, Default)]
pub struct Inside {
    pub cell: Option<u64>,
    /// How many lists it is in.
    pub lists: usize,
    /// Of the block, when it is one of a page itself.
    pub width: Option<Pixels>,
    /// These are the blocks of a column, so each has a handle.
    pub is_column: bool,
}

impl RichText {
    /// One of the outermost blocks.
    pub fn item(
        &mut self,
        index: usize,
        width: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(node) = self.listed.get(index).cloned() else {
            return div().into_any_element();
        };
        let above = index
            .checked_sub(1)
            .and_then(|above| self.listed.get(above));
        let gap = gap(above, &node);
        let inside = Inside {
            width,
            ..Inside::default()
        };
        let block = self.block(&node, inside, window, cx);
        // On a page this scrolls along.
        let hint = (self.about.page && self.is_blank()).then(|| {
            text_style(&TextKind::Paragraph, div(), cx)
                .when(self.about.plain, title)
                .absolute()
                .top_0()
                .text_color(cx.roles().text_muted)
                .child(self.about.hint.clone())
        });
        let beside = match self.is_on_page() {
            true => self.beside(&node, gap, true, cx),
            false => Vec::new(),
        };
        div()
            .id(("block", node.key()))
            .relative()
            .w_full()
            .pt(gap)
            .children(beside)
            .child(block)
            .children(hint)
            .into_any_element()
    }

    pub fn blocks(
        &mut self,
        nodes: &[Node],
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let has_handles = inside.is_column && self.is_on_page();
        let inside = Inside {
            width: None,
            is_column: false,
            ..inside
        };
        let mut all = v_flex().w_full().min_w_0();
        let mut above = None;
        for node in nodes {
            let block = self.block(node, inside, window, cx);
            let gap = gap(above, node);
            let row = div().w_full().pt(gap);
            let row = match has_handles {
                true => row
                    .relative()
                    .group(group(node.key()))
                    .children(self.beside(node, gap, false, cx)),
                false => row,
            };
            all = all.child(row.child(block));
            above = Some(node);
        }
        all
    }

    fn block(
        &mut self,
        node: &Node,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let marked = self.marked(node, window);
        match node {
            Node::Text(it) => self.text_block(it, marked, inside, window, cx),
            Node::Holder(it) => self.holder(it, inside, window, cx),
            Node::Whole(it) if self.about.page && it.kind() == Whole::Chart => {
                self.chart(it, marked, inside, window, cx)
            }
            Node::Whole(it) => self.whole(it, marked, inside, window, cx),
        }
    }

    fn text_block(
        &mut self,
        node: &TextNode,
        marked: Marked,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let around = self.is_on_page().then(|| self.about.pictures.clone());
        let places = self.places.clone();
        let line = LeafText::new(node, inside.cell, marked, places, around.as_deref(), cx);
        let text = text_style(&node.kind, div(), cx);
        // As the summary in the panel.
        let text = text.when(self.about.plain, title);
        let text = match self.is_on_page() {
            true => {
                let look = node.look();
                let text = rich_text::aligned(text, &look);
                text.when(look.small, |text| text.text_xs())
            }
            false => text,
        };
        match &node.kind {
            TextKind::Paragraph if self.about.page && !self.about.plain => {
                // Confluence keeps some macros in a line of their own. What it shows is below its
                // name, and only the name is text.
                let alone = match &node.line.atoms[..] {
                    [one] if node.line.text.chars().count() == 1 => match &one.inline {
                        // The name of a variable is all there is to it.
                        Inline::Macro(it) if it.anchor().is_none() && variable_of(it).is_none() => {
                            Some(it.clone())
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let shown = alone.map(|it| {
                    let blocks = vec![Block::Macro(it)].into();
                    let around = self.about.pictures.clone();
                    let shown = rich_text::RichText::new(("shown", node.key), blocks, around);
                    let at = Spot {
                        text: node.key,
                        at: 0,
                    };
                    // As on its name: a press selects the macro and opens nothing in it.
                    let over = div()
                        .id(("macro-in-line", node.key))
                        .role(Role::Figure)
                        .aria_label("What the macro shows")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .cursor_default()
                        .block_mouse_except_scroll()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.press_macro(at, event.click_count, window, cx);
                            }),
                        );
                    div()
                        .relative()
                        .track_focus(&self.guard_macro(node.key, window, cx))
                        .child(shown.still_with_macros())
                        .child(over)
                });
                v_flex()
                    .child(text.child(line))
                    .children(shown)
                    .into_any_element()
            }
            TextKind::Paragraph | TextKind::Heading(_) => text.child(line).into_any_element(),
            TextKind::Code { .. } => {
                // The box is only as wide as the text, so a click next to it has to find it too.
                let line = div().flex_none().min_w_full().px_3().py_2().child(line);
                let line = self.scroll_sideways(node.key, div().flex().child(line));
                text_style(&node.kind, code(cx).p_0(), cx)
                    .child(line)
                    .into_any_element()
            }
            TextKind::Task { done } => {
                let (icon, color) = match done {
                    true => (IconName::SquareCheck, roles.accent_text),
                    false => (IconName::Square, roles.line_input),
                };
                let key = node.key;
                let check = h_flex()
                    .id(("check", key))
                    .role(Role::CheckBox)
                    .aria_label(node.line.text.clone())
                    .aria_toggled(match done {
                        true => gpui_kit::accesskit::Toggled::True,
                        false => gpui_kit::accesskit::Toggled::False,
                    })
                    .h(LINE)
                    // Easier to hit, and in the same place.
                    .px_1()
                    .mx(px(-4.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .child(Icon::new(icon).size_4().text_color(color))
                    // Ticking a task doesn't move the caret.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(Act::Check(key), window, cx);
                        this.reveal = false;
                    }))
                    .test_support();
                h_flex()
                    .items_start()
                    .gap_2()
                    .pl_1()
                    .child(check)
                    .child(text.flex_1().min_w_0().child(line))
                    .into_any_element()
            }
            TextKind::Decision => {
                let icon = Icon::new(IconName::Milestone).size_4();
                let icon = icon.text_color(roles.success);
                h_flex()
                    .items_start()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .bg(roles.sunken)
                    .child(h_flex().h(LINE).flex_shrink_0().child(icon))
                    .child(text.flex_1().min_w_0().child(line))
                    .into_any_element()
            }
        }
    }

    fn holder(
        &mut self,
        node: &HolderNode,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let nodes = &node.children;
        match &node.kind {
            Holder::Bullets => self.list(node, None, inside, window, cx),
            Holder::Numbers { first } => self.list(node, Some(*first), inside, window, cx),
            Holder::Tasks => {
                let blocks = nodes.iter().map(|child| {
                    let is_nested = matches!(child, Node::Holder(_));
                    let block = self.block(child, inside, window, cx);
                    div().w_full().when(is_nested, |it| it.pl_6()).child(block)
                });
                let blocks: Vec<_> = blocks.collect();
                v_flex().gap(ITEM_GAP).children(blocks).into_any_element()
            }
            Holder::Quote => {
                let blocks = self.blocks(nodes, inside, window, cx);
                quote(cx).child(blocks).into_any_element()
            }
            Holder::Panel(kind) => {
                let blocks = self.blocks(nodes, inside, window, cx);
                panel(kind, cx)
                    .id(("panel", node.key))
                    .child(blocks.flex_1())
                    .into_any_element()
            }
            Holder::Expand { title } => self.expand(node, title, inside, window, cx),
            Holder::Table => self.table(node, inside, window, cx),
            Holder::Macro(_) => {
                let name = self.name_of_macro(node.attrs());
                let words = div().min_w_0().truncate().child(name.clone());
                let words = with_whole_name(words.id(("macro-name", node.key)), &name);
                let title = text_style(&TextKind::Paragraph, h_flex(), cx)
                    .gap_2()
                    .text_color(cx.roles().text_muted)
                    .child(Icon::new(IconName::Puzzle).size_4().flex_shrink_0())
                    .child(words.test_support());
                let at = Spot {
                    text: node.key,
                    at: 0,
                };
                // They are there for who comes near, with the mouse or the caret.
                let is_near = self.is_at_macro(at);
                let group = SharedString::from(format!("macro-{}", node.key));
                let buttons = h_flex()
                    .flex_shrink_0()
                    .when(!is_near, |it| unseen(it).group_hover(group.clone(), seen))
                    // A press there isn't one in the text.
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .children(match self.about.page {
                        true => self.macro_buttons(at, false, cx),
                        false => Vec::new(),
                    });
                let title = title.child(div().flex_1()).child(buttons);
                let blocks = self.blocks(nodes, inside, window, cx);
                v_flex()
                    .id(("macro", node.key))
                    .group(group)
                    .role(Role::Group)
                    .aria_label(name)
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .bg(cx.roles().sunken)
                    .child(title)
                    .child(blocks)
                    .test_support()
                    .into_any_element()
            }
            Holder::Layout => {
                // Without room they are below each other, as in the reading view.
                let beside = inside
                    .width
                    .filter(|it| *it >= COLUMNS_FROM && nodes.len() > 1);
                if let Some(width) = beside {
                    return self.columns(node, width, inside, window, cx);
                }
                let columns = nodes.iter().enumerate().map(|(at, column)| {
                    let name = format!("Column {} of {}", at + 1, nodes.len());
                    let above = at.checked_sub(1).and_then(|above| nodes.get(above));
                    let block = self.block(column, inside, window, cx);
                    div()
                        .id(("column", column.key()))
                        .role(Role::Group)
                        .aria_label(name)
                        .w_full()
                        .pt(gap(above, column))
                        .child(block)
                        .test_support()
                });
                let columns: Vec<_> = columns.collect();
                v_flex()
                    .id(("columns", node.key))
                    .role(Role::Group)
                    .aria_label("Columns")
                    .w_full()
                    .min_w_0()
                    .children(columns)
                    .test_support()
                    .into_any_element()
            }
            Holder::Item | Holder::Decisions | Holder::Row | Holder::Cell { .. } => {
                self.blocks(nodes, inside, window, cx).into_any_element()
            }
            Holder::Column { .. } => {
                let inside = Inside {
                    is_column: true,
                    ..inside
                };
                self.blocks(nodes, inside, window, cx).into_any_element()
            }
        }
    }

    /// Columns next to each other. Each is a place of its own for the mouse and the arrows.
    fn columns(
        &mut self,
        node: &HolderNode,
        width: Pixels,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = node.children.len();
        let room = width - BETWEEN * (count - 1) as f32;
        let wide = node.children.iter().map(|column| match column {
            Node::Holder(it) => match it.kind {
                Holder::Column { width } => width,
                _ => 0.,
            },
            _ => 0.,
        });
        let shares = shares(wide);
        let columns = node.children.iter().zip(shares).enumerate();
        let columns = columns.map(|(at, (column, share))| {
            let key = column.key();
            let inside = Inside {
                cell: Some(key),
                is_column: true,
                ..inside
            };
            let blocks = self.blocks(column.children(), inside, window, cx);
            let places = self.places.clone();
            let place = canvas(
                move |bounds, _, _| _ = places.borrow_mut().cells.insert(key, bounds),
                |_, (), _, _| (),
            );
            div()
                .id(("column", key))
                .role(Role::Group)
                .aria_label(format!("Column {} of {count}", at + 1))
                .relative()
                .flex_none()
                .w(room * share)
                .child(place.absolute().inset_0())
                .child(blocks)
                .test_support()
        });
        let columns: Vec<_> = columns.collect();
        div()
            .id(("columns", node.key))
            .role(Role::Group)
            .aria_label("Columns")
            .flex()
            .gap(BETWEEN)
            .children(columns)
            .test_support()
            .into_any_element()
    }

    fn list(
        &mut self,
        node: &HolderNode,
        first: Option<u64>,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.roles().text_muted;
        let depth = inside.lists;
        let deeper = Inside {
            lists: depth + 1,
            ..inside
        };
        let width = indent(first, node.children.len());
        let items = node.children.iter().enumerate().map(|(index, item)| {
            let marker = text_style(&TextKind::Paragraph, h_flex(), cx)
                .w(width)
                .pr_2()
                .flex_shrink_0()
                .justify_end()
                .pt(marker_top(item.children().first()))
                .text_color(muted)
                .child(marker(first, index, depth));
            let item = self.blocks(item.children(), deeper, window, cx).flex_1();
            h_flex().items_start().child(marker).child(item)
        });
        let items: Vec<_> = items.collect();
        v_flex()
            .gap(ITEM_GAP)
            .when(depth >= DEEPEST, |list| list.ml(-width))
            .children(items)
            .into_any_element()
    }

    fn expand(
        &mut self,
        node: &HolderNode,
        title: &str,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = node.key;
        let input = self.title(key, title, window, cx);
        let is_open = !self.folded.contains(&key);
        let (icon, name) = match is_open {
            true => (IconName::ChevronDown, "Fold"),
            false => (IconName::ChevronRight, "Unfold"),
        };
        let fold = Button::new(("fold", key))
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(name)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.folded.remove(&key) {
                    this.folded.insert(key);
                }
                cx.notify();
            }));
        let head = h_flex()
            .w_full()
            .gap_1()
            .py_0p5()
            // The input has the mouse to itself.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(fold)
            .child(
                div()
                    .flex_1()
                    .h(LINE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        Input::new(&input)
                            .aria_label("Title")
                            .appearance(false)
                            .small()
                            .p_0()
                            .h(LINE),
                    ),
            );
        let body = is_open.then(|| {
            let blocks = self.blocks(&node.children, inside, window, cx);
            div().pl_7().pt_1().child(blocks)
        });
        v_flex().child(head).children(body).into_any_element()
    }

    /// The input for the title of an expand.
    fn title(
        &mut self,
        key: u64,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, was, _)) = self.titles.get_mut(&key) {
            let input = input.clone();
            // After an undo.
            if was != title {
                *was = title.into();
                let title = SharedString::from(title.to_string());
                input.update(cx, |input, cx| input.set_value(title, window, cx));
            }
            return input;
        }
        let first = SharedString::from(title.to_string());
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Give this expand a title")
                .default_value(first)
        });
        let changed =
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let title = input.read(cx).value().to_string();
                        if let Some((_, was, _)) = this.titles.get_mut(&key) {
                            was.clone_from(&title);
                        }
                        this.act(Act::Title(key, title), window, cx);
                        this.reveal = false;
                    }
                    InputEvent::PressEnter { .. } => this.focus.focus(window, cx),
                    _ => {}
                },
            );
        self.titles
            .insert(key, (input.clone(), title.into(), changed));
        input
    }

    fn name_of_macro(&self, attrs: &Value) -> SharedString {
        match self.about.page {
            true => macros::name_of(&Macro::of(attrs)),
            false => macro_name(attrs).into(),
        }
    }

    /// A rule, a picture, or something else that is selected as one. It looks as in the panel.
    fn whole(
        &mut self,
        node: &WholeNode,
        marked: Marked,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let (icon, mut name) = whole_name(node);
        if self.about.page && node.name == "extension" {
            name = self.name_of_macro(&node.raw["attrs"]);
        }
        // ponytail: read again for every frame, here and for the gaps around it. Keep it per block
        // if a text full of them is slow.
        let shown = match self.about.page {
            true => Some(look::whole_on_page(&self.resized(node))),
            false => look::whole(node),
        };
        let is_named = shown.is_none();
        let content = match shown {
            Some(blocks) => {
                let id = ("shown", node.key);
                let around = self.about.pictures.clone();
                let shown = rich_text::RichText::new(id, blocks.into(), around);
                let shown = shown.still_with_macros().like_a_page(self.about.page);
                let shown = shown.into_any_element();
                match node.name == "extension" && self.about.page {
                    true => div()
                        .track_focus(&self.guard_macro(node.key, window, cx))
                        .child(shown)
                        .into_any_element(),
                    false => shown,
                }
            }
            None => h_flex()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .text_color(roles.text_muted)
                .child(Icon::new(icon).size_4().flex_shrink_0())
                .child(div().min_w_0().truncate().child(name.clone()))
                .into_any_element(),
        };
        let is_selected = marked.selected.as_ref().is_some_and(|it| !it.is_empty());
        // Only what looks like text needs to say so.
        let cannot = "Jirst can't edit this yet";
        let has_popup = match &*node.name {
            "bodiedSyncBlock" => self.about.pictures.has_page.get(),
            "mediaSingle" | "mediaGroup" | "blockCard" | "embedCard" => self.is_on_page(),
            _ => false,
        };
        let why = (is_selected && node.has_text() && name != cannot && !has_popup).then(|| {
            div()
                .absolute()
                .top_0()
                .right_0()
                .px_2()
                .py_0p5()
                .rounded(cx.theme().radius)
                .bg(roles.raised)
                .border_1()
                .border_color(roles.line)
                .text_xs()
                .text_color(roles.text_muted)
                .child(format!("{name}: {cannot}"))
        });
        let handles = is_selected.then(|| self.sides(node, cx)).flatten();
        let mark = mark_whole(node.key, inside.cell, marked, self.places.clone());
        // Takes the mouse from what is in it: a press selects the block and opens nothing.
        let over = div()
            .id(("over", node.key))
            .absolute()
            .inset_0()
            .cursor_default()
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_drop(cx.listener(Self::drop))
            .child(mark)
            .children(why)
            .when(is_named, |it| with_whole_name(it, &name));
        text_style(&TextKind::Paragraph, div(), cx)
            .id(("whole", node.key))
            .role(Role::Figure)
            .aria_label(name)
            .relative()
            .child(content)
            .child(over)
            .children(handles)
            .test_support()
            .into_any_element()
    }

    /// A box that scrolls sideways by itself when its content is wider.
    pub fn scroll_sideways(&mut self, key: u64, content: Div) -> Div {
        self.scroll_sideways_with(key, content, px(0.))
    }

    /// The same with room above and at the left of it, for what stands outside the content. That
    /// room is taken from what is around it, so the content stays in its place.
    pub fn scroll_sideways_with(&mut self, key: u64, content: Div, outside: Pixels) -> Div {
        let handle = self.sideways.entry(key).or_default();
        let area = content
            .id(("sideways", key))
            .map(|area| match outside > px(0.) {
                true => area.mt(-outside).pt(outside).ml(-outside).pl(outside),
                false => area.w_full(),
            })
            .overflow_x_scroll()
            // The wheel is for the whole text. Shift turns it sideways.
            .restrict_scroll_to_axis()
            .track_scroll(handle)
            .test_support();
        let scrollbar = Scrollbar::horizontal(handle).id(ElementId::from(("scrollbar", key)));
        // In a column, so that the room outside isn't taken from what is around this too.
        v_flex()
            .relative()
            .w_full()
            .child(area)
            .child(div().absolute().inset_0().child(scrollbar))
    }
}

/// Remembers where a block is, and draws the selection and caret on it.
pub(super) fn mark_whole(
    key: u64,
    cell: Option<u64>,
    marked: Marked,
    places: Places,
) -> impl IntoElement + use<> {
    let caret = marked.caret;
    canvas(
        move |bounds, window, _| {
            let leaf = Leaf::whole(bounds, cell);
            if marked.reveal.is_some() {
                window.request_autoscroll(bounds);
            }
            let caret = caret.map(|(at, _)| leaf.caret(at, false));
            places.borrow_mut().leaves.insert(key, leaf);
            caret
        },
        move |bounds: Bounds<Pixels>, caret, window, cx: &mut App| {
            if marked.selected.is_some_and(|selected| !selected.is_empty()) {
                let corner = cx.theme().radius;
                window.paint_quad(fill(bounds, selection(cx)).corner_radii(corner));
            }
            if let Some(caret) = caret {
                window.paint_quad(fill(caret, cx.roles().text));
            }
        },
    )
    .absolute()
    .inset_0()
}

fn words(value: &Value) -> Option<String> {
    let text = value.as_str().map(str::trim);
    text.filter(|text| !text.is_empty()).map(String::from)
}

fn with(what: &str, name: Option<String>) -> String {
    match name {
        Some(name) => format!("{what}: {name}"),
        None => what.into(),
    }
}

/// A tooltip with all of a name that may be cut off.
fn with_whole_name(it: Stateful<Div>, name: &SharedString) -> Stateful<Div> {
    let name = name.clone();
    it.when(name.len() >= LONG_NAME, |it| {
        it.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
    })
}

/// What a macro is called, with or without text in it.
fn macro_name(attrs: &Value) -> String {
    let title = words(&attrs["parameters"]["macroMetadata"]["title"]);
    let name = title
        .or_else(|| words(&attrs["text"]))
        .or_else(|| words(&attrs["extensionKey"]));
    with("Add-on", name)
}

/// What a grey block is, in words.
fn whole_name(node: &WholeNode) -> (IconName, SharedString) {
    let attrs = &node.raw["attrs"];
    let (icon, name) = match node.name.as_str() {
        "rule" => (IconName::Minus, "Divider".into()),
        "mediaSingle" => {
            let media = &node.raw["content"][0]["attrs"];
            let name = words(&media["alt"]).or_else(|| words(&media["url"]));
            (IconName::Image, with("Picture", name))
        }
        "mediaGroup" => (IconName::File, "Files".into()),
        "layoutSection" => (IconName::Columns2, "Columns".into()),
        "blockCard" | "embedCard" => (IconName::Link, with("Link", words(&attrs["url"]))),
        "taskList" => (IconName::SquareCheck, "Action items".into()),
        "extension" | "bodiedExtension" | "multiBodiedExtension" => {
            (IconName::Puzzle, macro_name(attrs))
        }
        "syncBlock" | "bodiedSyncBlock" => (IconName::RefreshCw, "Synced block".into()),
        _ => (IconName::Puzzle, "Jirst can't edit this yet".into()),
    };
    (icon, name.into())
}
