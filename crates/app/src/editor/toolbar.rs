//! The buttons above the text.

use std::iter;

use gpui_kit::{
    App, Context, Div, Hsla, IntoElement, Pixels, Role, SharedString, Stateful, WeakEntity, Window,
    accesskit::Toggled,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Marks,
    editor::{Holder, Node, TextKind},
};

use super::{
    CONTEXT, Command, Do, RichText,
    insert::{Adds, INSERTS},
};
use crate::{
    theme::{ActiveRoles, chosen_background, chosen_text},
    ui::chosen,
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

/// These have a button when there is room, and are behind the "+" when there isn't. The first one
/// goes first: typing `:` or `@` does the same.
const LEAVE: [&str; 5] = ["Emoji", "Mention", "Action item", "Numbered list", "Link"];
/// The room that one button takes.
const BUTTON: Pixels = px(26.);
/// The room of the button with the longest text style.
const STYLE: Pixels = px(108.);
/// The room that all of them need.
const ALL: Pixels = px(424.);

/// These have a button or the menu for the text style, so they aren't behind the "+" too.
fn has_button(name: &str, left: &[&str]) -> bool {
    let buttons = ["Normal text", "Bullet list"];
    name.starts_with("Heading")
        || buttons.contains(&name)
        || LEAVE.contains(&name) && !left.contains(&name)
}

/// The buttons that don't fit in a row this wide.
fn that_leave(width: Pixels) -> &'static [&'static str] {
    let short = ((ALL - width) / BUTTON).ceil().max(0.) as usize;
    &LEAVE[..short.min(LEAVE.len())]
}

/// What is on for the selection.
struct State {
    marks: Marks,
    kind: TextKind,
    bullets: bool,
    numbers: bool,
    tasks: bool,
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
        }
    }

    pub fn toolbar(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let state = self.state();
        let width = self.toolbar_width.clone();
        let left = width.get().map_or(&[][..], that_leave);
        let stays = |name: &str| !left.contains(&name);
        let view = cx.weak_entity();
        let button =
            |id: &'static str, name: &'static str, icon: IconName, on: bool, command: Command| {
                chosen(Button::new(id), on, cx)
                    .toggled(on)
                    .ghost()
                    .small()
                    .icon(icon)
                    .accessibility_label(name)
                    .tooltip_with_action(name, &Do(command.clone()), Some(CONTEXT))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.press(&command, window, cx)),
                    )
            };
        let line = || div().w_px().h_4().mx_1().flex_shrink_0().bg(roles.line);

        let kinds = [
            ("Normal text", Command::Text, TextKind::Paragraph),
            ("Heading 1", Command::Heading(1), TextKind::Heading(1)),
            ("Heading 2", Command::Heading(2), TextKind::Heading(2)),
            ("Heading 3", Command::Heading(3), TextKind::Heading(3)),
            ("Heading 4", Command::Heading(4), TextKind::Heading(4)),
            ("Heading 5", Command::Heading(5), TextKind::Heading(5)),
            ("Heading 6", Command::Heading(6), TextKind::Heading(6)),
        ];
        let now = kinds.iter().find(|(.., kind)| *kind == state.kind);
        let now = now.map_or("Normal text", |(name, ..)| *name);
        let (focus, kind) = (self.focus.clone(), state.kind.clone());
        let kind = Button::new("text-style")
            .ghost()
            .small()
            .label(now)
            // The other buttons stay in place when the caret goes to a heading.
            .w(STYLE)
            .accessibility_label(format!("Text style: {now}"))
            .dropdown_caret(true)
            .tooltip("Text style")
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.action_context(focus.clone());
                kinds.iter().fold(menu, |menu, (name, command, of)| {
                    menu.menu_with_check(*name, *of == kind, Box::new(Do(command.clone())))
                })
            });

        let marks = &state.marks;
        let more = [
            ("Underline", Command::Underline, marks.underline),
            ("Strikethrough", Command::Strike, marks.strike),
            ("Code", Command::Code, marks.code),
            ("Subscript", Command::Sub, marks.sub),
            ("Superscript", Command::Sup, marks.sup),
        ];
        let focus = self.focus.clone();
        let more_on = more.iter().any(|(.., on)| *on);
        let more = chosen(Button::new("more-formatting"), more_on, cx)
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label("More formatting")
            .tooltip("More formatting")
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.action_context(focus.clone());
                let menu = more.iter().fold(menu, |menu, (name, command, on)| {
                    menu.menu_with_check(*name, *on, Box::new(Do(command.clone())))
                });
                menu.separator()
                    .menu("Clear formatting", Box::new(Do(Command::Clear)))
            });

        let colors = colors(marks, view.clone(), cx);

        let menu_view = view;
        let can_be_template = self.can_be_template(cx);
        let can_add = INSERTS
            .iter()
            .map(|it| self.can_add(it))
            .collect::<Vec<_>>();
        let insert = Button::new("insert")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .accessibility_label("Insert")
            .tooltip("Insert, or type /")
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.scrollable(true).max_h(px(420.));
                let others = INSERTS.iter().zip(&can_add);
                let others = others.filter(|(it, can)| **can && !has_button(it.name, left));
                let menu = others.fold(menu, |menu, (insert, _)| {
                    let view = menu_view.clone();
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
                let view = menu_view.clone();
                let save = PopupMenuItem::new("Save as template")
                    .icon(Icon::new(IconName::Bookmark))
                    .disabled(!can_be_template)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.focus.focus(window, cx);
                            this.name_template(window, cx);
                        });
                    });
                menu.separator().item(save)
            });
        let is_code = matches!(state.kind, TextKind::Code { .. });
        let mention = (self.about.people.is_some() && stays("Mention")).then(|| {
            Button::new("mention")
                .disabled(is_code)
                .ghost()
                .small()
                .icon(IconName::AtSign)
                .accessibility_label("Mention")
                .tooltip("Mention, or type @")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.add(&Adds::Mention, None, window, cx);
                }))
        });
        let emoji = Button::new("emoji")
            .ghost()
            .small()
            .icon(IconName::FaceSlightlySmiling)
            .accessibility_label("Emoji")
            .tooltip("Emoji, or type :")
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.add(&Adds::Emoji, None, window, cx);
            }));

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
                let is_same = |old: Option<Pixels>| old.map(that_leave) == now.map(that_leave);
                if !is_same(width.replace(now)) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .gap_0p5()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(roles.line)
            .child(kind)
            .child(line())
            .child(button(
                "bold",
                "Bold",
                IconName::Bold,
                marks.bold,
                Command::Bold,
            ))
            .child(button(
                "italic",
                "Italic",
                IconName::Italic,
                marks.italic,
                Command::Italic,
            ))
            .child(more)
            .child(colors)
            .child(line())
            .child(button(
                "bullets",
                "Bullet list",
                IconName::List,
                state.bullets,
                Command::Bullets,
            ))
            .children(stays("Numbered list").then(|| {
                button(
                    "numbers",
                    "Numbered list",
                    IconName::ListOrdered,
                    state.numbers,
                    Command::Numbers,
                )
            }))
            .children(stays("Action item").then(|| {
                button(
                    "tasks",
                    "Action item",
                    IconName::SquareCheck,
                    state.tasks,
                    Command::Tasks,
                )
            }))
            .child(line())
            .children(stays("Link").then(|| {
                button(
                    "link",
                    "Link",
                    IconName::Link,
                    marks.link.is_some(),
                    Command::Link,
                )
            }))
            .children(mention)
            .children(stays("Emoji").then_some(emoji))
            .child(insert)
            .rounded_t(cx.theme().radius)
            .test_support()
    }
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
        .accessibility_label("Colour of text and background")
        .tooltip("Colour of text and background");
    Popover::new("colours")
        .trigger(button)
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
