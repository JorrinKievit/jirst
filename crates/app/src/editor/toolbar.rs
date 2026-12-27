//! The buttons above the text.

use std::iter;

use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, Div, Hsla, IntoElement, MouseButton, Pixels, Role,
    SharedString, Stateful, WeakEntity, Window,
    accesskit::Toggled,
    anchored,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, ThemeStyled, WindowExt as _,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        popover::Popover,
        tooltip::Tooltip,
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Align, Look, Marks},
    editor::{Holder, Node, Selection, TextKind},
};

use super::{
    CONTEXT, Command, Do, RichText, RichTextEvent, Wants,
    block_menu::PageAct,
    columns::columns_menu,
    insert::{Adds, INSERTS},
    templates,
};
use crate::{
    message::Notification,
    theme::{ActiveRoles, chosen_background, chosen_text},
    ui::{Hint, chosen},
    wiki::edit::TOOLS,
};

/// Jira's colours for text, and for the background of it.
// Jira has "Orange" (#ff5630) too. Where it is made readable it's the same as "Red".
const TEXT_COLORS: [(&str, &str); 7] = [
    ("Grey", "#97a0af"),
    ("Blue", "#0747a6"),
    ("Teal", "#008da6"),
    ("Green", "#006644"),
    ("Yellow", "#ff991f"),
    ("Red", "#bf2600"),
    ("Purple", "#6554c0"),
];
const BACK_COLORS: [(&str, &str); 8] = [
    ("Grey", "#dcdfe4"),
    ("Teal", "#c6edfb"),
    ("Green", "#baf3db"),
    ("Lime", "#d3f1a7"),
    ("Yellow", "#f8e6a0"),
    ("Orange", "#fedec8"),
    ("Pink", "#fdd0ec"),
    ("Purple", "#dfd8fd"),
];

/// What Ctrl+Alt+Y puts behind words: the yellow of [`BACK_COLORS`].
pub const HIGHLIGHT: &str = "#f8e6a0";

/// These have a button when there is room, and are behind the "+" when there isn't. The first one
/// goes first: typing `:` or `@` does the same.
const LEAVE: [&str; 5] = ["Emoji", "Mention", "Action item", "Numbered list", "Link"];
/// The room that one button takes.
const BUTTON: Pixels = px(26.);
/// The room of the button with the longest text style.
const STYLE: Pixels = px(108.);
/// The room that all of them need.
const ALL: Pixels = px(424.);
/// The same for a page, which has more of them. What goes by keys that everyone knows goes first.
/// The ones that aren't behind the "+" are in "More formatting" then.
const LEAVE_ON_PAGE: [&str; 13] = [
    "Emoji",
    "Mention",
    "Redo",
    "Undo",
    "Action item",
    "Numbered list",
    "Outdent",
    "Indent",
    "Table",
    "Picture, film or file",
    "Link",
    "Columns",
    "Alignment",
];
/// Nine buttons and two lines more.
const ALL_ON_PAGE: Pixels = px(706.);

/// Whether the buttons are at the selected words. Without it they stay above the text.
const TOOLBAR_AT_WORDS: &str = "app.wiki_toolbar_at_words";

pub(super) fn is_unpinned(cx: &App) -> bool {
    let read = templates::copy(cx).and_then(|copy| {
        let store = copy.store.borrow();
        store.as_ref()?.setting(TOOLBAR_AT_WORDS).ok()?
    });
    read.as_deref() == Some("true")
}

/// These have a button or the menu for the text style, so they aren't behind the "+" too.
fn has_button(name: &str, left: &[&str]) -> bool {
    let buttons = ["Normal text", "Bullet list"];
    name.starts_with("Heading")
        || buttons.contains(&name)
        || LEAVE.contains(&name) && !left.contains(&name)
}

/// The buttons that don't fit in a row this wide.
fn that_leave(width: Pixels, is_page: bool) -> &'static [&'static str] {
    let (all, leave) = match is_page {
        true => (ALL_ON_PAGE, &LEAVE_ON_PAGE[..]),
        false => (ALL, &LEAVE[..]),
    };
    let short = ((all - width) / BUTTON).ceil().max(0.) as usize;
    &leave[..short.min(leave.len())]
}

/// What is on for the selection.
struct State {
    marks: Marks,
    kind: TextKind,
    bullets: bool,
    numbers: bool,
    tasks: bool,
    look: Look,
}

impl RichText {
    fn state(&self) -> State {
        let around = self.around();
        let kind = match around.last() {
            Some(Node::Text(it)) => it.kind.clone(),
            _ => TextKind::Paragraph,
        };
        let list = around.iter().rev().find_map(|node| match node {
            Node::Holder(it) if matches!(it.kind, Holder::Item) => None,
            Node::Holder(it) => Some(it.kind.clone()),
            _ => None,
        });
        State {
            marks: self.editor.marks(),
            kind,
            bullets: matches!(list, Some(Holder::Bullets)),
            numbers: matches!(list, Some(Holder::Numbers { .. })),
            tasks: matches!(list, Some(Holder::Tasks)),
            look: self.look_here(),
        }
    }

    pub fn toolbar(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (width, is_page) = (self.toolbar_width.clone(), self.is_on_page());
        let bar = Bar {
            state: self.state(),
            left: width.get().map_or(&[][..], |it| that_leave(it, is_page)),
        };
        let tools = TOOLBAR.iter().filter_map(|tool| tool(self, &bar, cx));
        let tools: Vec<_> = tools.collect();
        h_flex()
            .id("toolbar")
            .role(Role::Toolbar)
            .aria_label("Formatting")
            .flex_shrink_0()
            // How wide it is shows in the first frame. Two rows in that one would move the text.
            .map(|bar| match width.get() {
                Some(_) => bar.flex_wrap(),
                None => bar.overflow_hidden(),
            })
            .on_prepaint(move |bounds, window, _| {
                // The room at both sides.
                let now = Some(bounds.size.width - px(16.));
                let left = |it: Option<Pixels>| it.map(|it| that_leave(it, is_page));
                let is_same = |old: Option<Pixels>| left(old) == left(now);
                if !is_same(width.replace(now)) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .gap_0p5()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.roles().line)
            .children(tools)
            .rounded_t(cx.theme().radius)
            .test_support()
    }

    /// How high the buttons above the text of a page are.
    pub fn tools_height(&self) -> Pixels {
        match self.is_unpinned {
            true => px(0.),
            false => TOOLS,
        }
    }

    /// The buttons at the selected words, for who doesn't want them above the text.
    pub(super) fn floating_toolbar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let is_free = self.drag.is_none()
            && self.popup.is_none()
            && self.menu.is_none()
            && self.find_bar.is_none()
            && !self.is_moving;
        if !(self.is_unpinned && is_free && self.has_selection()) {
            return None;
        }
        // Someone types elsewhere, such as in the title. A menu of these buttons may have it.
        if !self.focus.is_focused(window) && window.has_focused_input(cx) {
            return None;
        }
        let place = self.selection_in_view()?;
        let most = window.viewport_size().width - px(32.);
        let bar = div()
            .id("floating-toolbar")
            .occlude()
            .popover_style(cx)
            .w((ALL_ON_PAGE + px(18.)).min(most))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.toolbar(window, cx))
            .test_support();
        let bar = anchored()
            .position(place.origin - point(px(0.), px(8.)))
            .anchor(Anchor::BottomLeft)
            .snap_to_window_with_margin(px(8.))
            .child(bar);
        Some(deferred(bar))
    }

    /// Where the selection starts, or the first of its texts that shows when that scrolled away.
    fn selection_in_view(&self) -> Option<Bounds<Pixels>> {
        let mut view = self.list.viewport_bounds();
        view.origin.y += self.free;
        view.size.height -= self.free;
        let shows = |it: &Bounds<Pixels>| it.bottom() > view.top() && it.top() < view.bottom();
        let Selection { anchor, head } = self.editor.selection();
        let (start, _) = self.in_order(anchor, head);
        let start = self.caret_bounds(start, false).filter(shows);
        start.or_else(|| {
            let places = self.places.borrow();
            let texts = self
                .selected
                .keys()
                .filter_map(|key| places.leaves.get(key));
            let texts = texts.map(|it| it.bounds).filter(shows);
            let mut first = texts.min_by_key(|it| it.top())?;
            first.origin.y = first.top().max(view.top());
            Some(first)
        })
    }

    /// For this text now, and for the ones that open later.
    pub fn turn_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_unpinned = !self.is_unpinned;
        let kept = templates::copy(cx).is_none_or(|copy| {
            let mut store = copy.store.borrow_mut();
            let to = self.is_unpinned.to_string();
            let done = store
                .as_mut()
                .map(|it| it.set_setting(TOOLBAR_AT_WORDS, &to));
            matches!(done, Some(Ok(_)))
        });
        if !kept {
            let words = "Jirst can't remember this now. After a restart the buttons are back where they were.";
            window.push_notification(Notification::warning(words), cx);
        }
        cx.emit(RichTextEvent::Wants(Wants::ToolsMoved));
        cx.notify();
    }

    pub fn is_unpinned(&self) -> bool {
        self.is_unpinned
    }
}

/// What the tools need to know.
pub struct Bar {
    state: State,
    /// The names of those without room.
    left: &'static [&'static str],
}

impl Bar {
    fn has(&self, name: &str) -> bool {
        !self.left.contains(&name)
    }
}

/// A button above the text, or nothing.
type Tool = fn(&RichText, &Bar, &mut Context<RichText>) -> Option<AnyElement>;

/// From left to right. A feature adds a line.
pub const TOOLBAR: &[Tool] = &[
    |text, bar, cx| {
        let is_off = !text.editor.can_undo();
        page_button(
            text,
            bar,
            "Undo",
            IconName::Undo2,
            Command::Undo,
            is_off,
            cx,
        )
    },
    |text, bar, cx| {
        let is_off = !text.editor.can_redo();
        page_button(
            text,
            bar,
            "Redo",
            IconName::Redo2,
            Command::Redo,
            is_off,
            cx,
        )
    },
    |text, bar, cx| match text.is_on_page() && bar.has("Undo") {
        true => line(text, bar, cx),
        false => None,
    },
    kind,
    line,
    |_, bar, cx| {
        let is_on = bar.state.marks.bold;
        let icon = IconName::Bold;
        Some(button("bold", "Bold", icon, is_on, Command::Bold, cx))
    },
    |_, bar, cx| {
        let is_on = bar.state.marks.italic;
        let icon = IconName::Italic;
        Some(button("italic", "Italic", icon, is_on, Command::Italic, cx))
    },
    more,
    |_, bar, cx| Some(colors(&bar.state.marks, cx.weak_entity(), cx).into_any_element()),
    line,
    alignment,
    |_, bar, cx| {
        let (icon, is_on) = (IconName::List, bar.state.bullets);
        let command = Command::Bullets;
        Some(button("bullets", "Bullet list", icon, is_on, command, cx))
    },
    |_, bar, cx| {
        let (icon, is_on) = (IconName::ListOrdered, bar.state.numbers);
        let name = "Numbered list";
        let has_room = bar.has(name);
        has_room.then(|| button("numbers", name, icon, is_on, Command::Numbers, cx))
    },
    |_, bar, cx| {
        let (icon, is_on) = (IconName::SquareCheck, bar.state.tasks);
        let name = "Action item";
        let has_room = bar.has(name);
        has_room.then(|| button("tasks", name, icon, is_on, Command::Tasks, cx))
    },
    |text, bar, cx| {
        let command = Command::Page(PageAct::Indent { more: false });
        let icon = IconName::ListIndentDecrease;
        page_button(text, bar, "Outdent", icon, command, false, cx)
    },
    |text, bar, cx| {
        let command = Command::Page(PageAct::Indent { more: true });
        let icon = IconName::ListIndentIncrease;
        page_button(text, bar, "Indent", icon, command, false, cx)
    },
    line,
    |text, bar, cx| {
        let is_on = bar.state.marks.link.is_some();
        let has_room = bar.has("Link");
        // Its key is another one in Confluence.
        let command = match text.is_on_page() {
            true => Command::LinkOnPage,
            false => Command::Link,
        };
        has_room.then(|| button("link", "Link", IconName::Link, is_on, command, cx))
    },
    |text, bar, cx| {
        let command = Command::Page(PageAct::Files);
        let icon = IconName::Image;
        page_button(text, bar, "Picture, film or file", icon, command, false, cx)
    },
    |text, bar, cx| {
        let icon = IconName::Table;
        page_button(text, bar, "Table", icon, Command::InsertTable, false, cx)
    },
    columns,
    mention,
    emoji,
    insert,
    |text, bar, cx| match text.is_on_page() {
        true => line(text, bar, cx),
        false => None,
    },
    |text, bar, cx| {
        let command = Command::Page(PageAct::Find);
        page_button(
            text,
            bar,
            "Find and replace",
            IconName::Search,
            command,
            false,
            cx,
        )
    },
    |text, _, cx| {
        let (name, icon) = match text.is_unpinned {
            true => ("Keep the buttons above the text", IconName::Pin),
            false => ("Show the buttons only at selected words", IconName::PinOff),
        };
        let command = Command::Page(PageAct::Pin);
        text.is_on_page()
            .then(|| button("pin-toolbar", name, icon, false, command, cx))
    },
];

/// One that only a page has.
fn page_button(
    text: &RichText,
    bar: &Bar,
    name: &'static str,
    icon: IconName,
    command: Command,
    is_off: bool,
    cx: &mut Context<RichText>,
) -> Option<AnyElement> {
    if !text.is_on_page() || !bar.has(name) {
        return None;
    }
    let button = Button::new(name)
        .ghost()
        .small()
        .icon(icon)
        .disabled(is_off)
        .accessibility_label(name)
        .tooltip_with_action(name, &Do(command.clone()), Some(CONTEXT))
        .on_click(cx.listener(move |this, _, window, cx| this.press(&command, window, cx)));
    Some(button.into_any_element())
}

const ALIGNS: [(&str, IconName, Align); 3] = [
    ("Align left", IconName::TextAlignStart, Align::Start),
    (
        "Align in the middle",
        IconName::TextAlignCenter,
        Align::Center,
    ),
    ("Align right", IconName::TextAlignEnd, Align::End),
];

fn alignment(text: &RichText, bar: &Bar, _: &mut Context<RichText>) -> Option<AnyElement> {
    if !text.is_on_page() || !bar.has("Alignment") {
        return None;
    }
    let (focus, now) = (text.focus.clone(), bar.state.look.align);
    let icon = ALIGNS.iter().find(|it| it.2 == now).map(|it| it.1);
    let button = Button::new("alignment")
        .ghost()
        .small()
        .icon(icon.unwrap_or(IconName::TextAlignStart))
        .accessibility_label("Alignment")
        .hint("Alignment")
        .dropdown_menu(move |menu, _, _| aligns(menu.action_context(focus.clone()), now));
    Some(button.into_any_element())
}

fn aligns(menu: PopupMenu, now: Align) -> PopupMenu {
    ALIGNS.iter().fold(menu, |menu, (name, _, to)| {
        let act = Do(Command::Page(PageAct::Align(*to)));
        menu.menu_with_check(*name, *to == now, Box::new(act))
    })
}

fn columns(text: &RichText, bar: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    if !text.is_on_page() || !bar.has("Columns") {
        return None;
    }
    let (focus, now) = (text.focus.clone(), text.columns_state());
    let button = chosen(Button::new("columns"), now.is_some(), cx)
        .ghost()
        .small()
        .icon(IconName::Columns2)
        .accessibility_label("Columns")
        .hint("Columns")
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.action_context(focus.clone());
            let (widths, width) = now.clone().unzip();
            columns_menu(menu, widths.as_deref(), width.unwrap_or_default())
        });
    Some(button.into_any_element())
}

fn button(
    id: &'static str,
    name: &'static str,
    icon: IconName,
    is_on: bool,
    command: Command,
    cx: &mut Context<RichText>,
) -> AnyElement {
    chosen(Button::new(id), is_on, cx)
        .toggled(is_on)
        .ghost()
        .small()
        .icon(icon)
        .accessibility_label(name)
        .tooltip_with_action(name, &Do(command.clone()), Some(CONTEXT))
        .on_click(cx.listener(move |this, _, window, cx| this.press(&command, window, cx)))
        .into_any_element()
}

fn line(_: &RichText, _: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    let line = div().w_px().h_4().mx_1().flex_shrink_0();
    Some(line.bg(cx.roles().line).into_any_element())
}

/// Of paragraphs on a page.
const SMALL: &str = "Small text";

fn kind(text: &RichText, bar: &Bar, _: &mut Context<RichText>) -> Option<AnyElement> {
    let kinds = [
        ("Normal text", Command::Text, TextKind::Paragraph),
        ("Heading 1", Command::Heading(1), TextKind::Heading(1)),
        ("Heading 2", Command::Heading(2), TextKind::Heading(2)),
        ("Heading 3", Command::Heading(3), TextKind::Heading(3)),
        ("Heading 4", Command::Heading(4), TextKind::Heading(4)),
        ("Heading 5", Command::Heading(5), TextKind::Heading(5)),
        ("Heading 6", Command::Heading(6), TextKind::Heading(6)),
    ];
    let (is_page, is_small) = (text.is_on_page(), bar.state.look.small);
    let now = kinds.iter().find(|(.., kind)| *kind == bar.state.kind);
    let now = match is_small {
        true => SMALL,
        false => now.map_or("Normal text", |(name, ..)| *name),
    };
    let (focus, kind) = (text.focus.clone(), bar.state.kind.clone());
    let button = Button::new("text-style")
        .ghost()
        .small()
        .label(now)
        // The other buttons stay in place when the caret goes to a heading.
        .w(STYLE)
        .accessibility_label(format!("Text style: {now}"))
        .dropdown_caret(true)
        .hint("Text style")
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.action_context(focus.clone());
            let menu = kinds.iter().fold(menu, |menu, (name, command, of)| {
                menu.menu_with_check(*name, *of == kind, Box::new(Do(command.clone())))
            });
            menu.when(is_page, |menu| {
                let small = Do(Command::Page(PageAct::Small));
                menu.separator()
                    .menu_with_check(SMALL, is_small, Box::new(small))
            })
        });
    Some(button.into_any_element())
}

fn more(text: &RichText, bar: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    let marks = &bar.state.marks;
    let more = [
        ("Underline", Command::Underline, marks.underline),
        ("Strikethrough", Command::Strike, marks.strike),
        ("Code", Command::Code, marks.code),
        ("Subscript", Command::Sub, marks.sub),
        ("Superscript", Command::Sup, marks.sup),
    ];
    let focus = text.focus.clone();
    // The ones without room that no other menu has.
    let left = |name: &str| text.is_on_page() && !bar.has(name);
    let steps = [
        ("Undo", Command::Undo),
        ("Redo", Command::Redo),
        ("Indent", Command::Page(PageAct::Indent { more: true })),
        ("Outdent", Command::Page(PageAct::Indent { more: false })),
    ];
    let steps: Vec<_> = steps.into_iter().filter(|it| left(it.0)).collect();
    let align = left("Alignment").then_some(bar.state.look.align);
    let columns = left("Columns").then(|| text.columns_state().unzip());
    let is_on = more.iter().any(|(.., on)| *on);
    let button = chosen(Button::new("more-formatting"), is_on, cx)
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .accessibility_label("More formatting")
        .hint("More formatting")
        .dropdown_menu(move |menu, window, cx| {
            let menu = menu.action_context(focus.clone());
            let menu = more.iter().fold(menu, |menu, (name, command, on)| {
                menu.menu_with_check(*name, *on, Box::new(Do(command.clone())))
            });
            let menu = menu
                .separator()
                .menu("Clear formatting", Box::new(Do(Command::Clear)));
            let menu = match align {
                Some(align) => aligns(menu.separator(), align),
                None => menu,
            };
            let menu = match &columns {
                Some((now, width)) => {
                    let (now, width) = (now.clone(), width.unwrap_or_default());
                    menu.separator()
                        .submenu("Columns", window, cx, move |menu, _, _| {
                            columns_menu(menu, now.as_deref(), width)
                        })
                }
                None => menu,
            };
            let menu = menu.when(!steps.is_empty(), |menu| menu.separator());
            steps.iter().fold(menu, |menu, (name, command)| {
                menu.menu(*name, Box::new(Do(command.clone())))
            })
        });
    Some(button.into_any_element())
}

fn mention(text: &RichText, bar: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    if text.about.people.is_none() || !bar.has("Mention") {
        return None;
    }
    let button = Button::new("mention")
        .disabled(matches!(bar.state.kind, TextKind::Code { .. }))
        .ghost()
        .small()
        .icon(IconName::AtSign)
        .accessibility_label("Mention")
        .tooltip("Mention, or type @")
        .on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.add(&Adds::Mention, None, window, cx);
        }));
    Some(button.into_any_element())
}

fn emoji(_: &RichText, bar: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    let button = Button::new("emoji")
        .ghost()
        .small()
        .icon(IconName::FaceSlightlySmiling)
        .accessibility_label("Emoji")
        .tooltip("Emoji, or type :")
        .on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.add(&Adds::Emoji, None, window, cx);
        }));
    bar.has("Emoji").then(|| button.into_any_element())
}

fn insert(text: &RichText, bar: &Bar, cx: &mut Context<RichText>) -> Option<AnyElement> {
    // The list of `/`, which has a search. What is selected would be in its way, and can go in
    // what is inserted.
    if text.is_on_page() && !text.has_selection() {
        let button = Button::new("insert")
            .disabled(matches!(bar.state.kind, TextKind::Code { .. }))
            .ghost()
            .small()
            .icon(IconName::Plus)
            .accessibility_label("Insert")
            .tooltip("Insert, or type /")
            .on_click(cx.listener(|this, _, window, cx| {
                this.press(&Command::Page(PageAct::Insert), window, cx);
            }));
        return Some(button.into_any_element());
    }
    let (view, left) = (cx.weak_entity(), bar.left);
    let can_be_template = text.can_be_template(cx);
    let can_add = INSERTS.iter().map(|it| text.can_add(it));
    let can_add: Vec<_> = can_add.collect();
    let button = Button::new("insert")
        .ghost()
        .small()
        .icon(IconName::Plus)
        .accessibility_label("Insert")
        .hint("Insert, or type /")
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.scrollable(true).max_h(px(420.));
            let others = INSERTS.iter().zip(&can_add);
            let others = others.filter(|(it, can)| **can && !has_button(it.name, left));
            let menu = others.fold(menu, |menu, (insert, _)| {
                let view = view.clone();
                let item = PopupMenuItem::new(insert.name)
                    .icon(Icon::new(insert.icon))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.focus.focus(window, cx);
                            this.add(&insert.adds, None, window, cx);
                        });
                    });
                menu.item(item)
            });
            let view = view.clone();
            let save = PopupMenuItem::new("Save as template")
                .icon(Icon::new(IconName::Bookmark))
                .disabled(!can_be_template)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.focus.focus(window, cx);
                        this.name_template(None, window, cx);
                    });
                });
            menu.separator().item(save)
        });
    Some(button.into_any_element())
}

/// Colours for the text and for behind it.
fn colors(marks: &Marks, view: WeakEntity<RichText>, cx: &App) -> impl IntoElement + use<> {
    let is = |now: &Option<String>, hex: Option<&str>| {
        now.as_deref().map(str::to_lowercase).as_deref() == hex
    };
    let rows = [
        ("Text", "Default", &marks.colour, &TEXT_COLORS[..]),
        ("Background", "None", &marks.background, &BACK_COLORS[..]),
    ];
    let rows = rows.map(|(of, none, now, colors)| {
        let none = (none, None);
        let colors = colors.iter().map(|(name, hex)| (*name, Some(*hex)));
        let all = iter::once(none).chain(colors);
        let all: Vec<_> = all.map(|(name, hex)| (name, hex, is(now, hex))).collect();
        (of, all)
    });
    let has_color = marks.colour.is_some() || marks.background.is_some();
    let button = chosen(Button::new("text-colour"), has_color, cx)
        .ghost()
        .small()
        .icon(IconName::Baseline)
        .accessibility_label("Colour of text and background");
    Popover::new("colours")
        .trigger(button.hint("Colour of text and background"))
        .content(move |_, _, cx| {
            let popover = cx.entity();
            let rows = rows.iter().map(|(of, colors)| {
                let swatches = colors.iter().map(|(name, hex, is_on)| {
                    let (hex, is_back) = (*hex, *of == "Background");
                    let roles = cx.roles();
                    let (text, back) = match (hex, is_back) {
                        (None, _) => (Some(roles.text), None),
                        (Some(hex), true) => (Some(roles.text), chosen_background(hex, cx)),
                        (Some(hex), false) => (chosen_text(hex, None, cx), None),
                    };
                    let (view, popover) = (view.clone(), popover.clone());
                    swatch(format!("{of}: {name}"), *is_on, back, cx)
                        .text_color(text.unwrap_or(roles.text))
                        .when(!is_on, |it| it.child("A"))
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |it, cx| it.dismiss(window, cx));
                            let command = match is_back {
                                true => Command::Background(hex),
                                false => Command::Color(hex),
                            };
                            let _ = view.update(cx, |it, cx| it.press(&command, window, cx));
                        })
                        .test_support()
                });
                let swatches = h_flex().gap_1().children(swatches);
                let of = div().text_xs().text_color(cx.roles().text_muted).child(*of);
                v_flex().gap_1().child(of).child(swatches)
            });
            let rows: Vec<_> = rows.collect();
            v_flex().gap_3().children(rows)
        })
}

/// One colour to choose, with a check on the one that is on.
pub fn swatch(
    name: impl Into<SharedString>,
    is_on: bool,
    back: Option<Hsla>,
    cx: &App,
) -> Stateful<Div> {
    let roles = cx.roles();
    let name = name.into();
    div()
        .id(name.clone())
        .role(Role::RadioButton)
        .aria_label(name.clone())
        .aria_selected(is_on)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .size_7()
        .flex()
        .items_center()
        .justify_center()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(roles.line)
        .bg(back.unwrap_or(roles.raised))
        .cursor_pointer()
        .hover(|it| it.border_color(roles.line_input))
        .tab_index(0)
        .focus_visible(|it| it.border_2().border_color(roles.accent_text))
        .when(is_on, |it| it.child(Icon::new(IconName::Check).size_4()))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}
