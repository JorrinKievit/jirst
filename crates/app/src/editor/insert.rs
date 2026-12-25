//! What `/` and `:` offer while you type, and the same things behind the "+" of the toolbar.

use std::collections::VecDeque;

use emojis::Emoji;
use gpui_kit::{
    App, Context, Global, IntoElement, MouseButton, Role, ScrollHandle, SharedString, Window,
    anchored,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, ThemeStyled, h_flex, v_flex},
    deferred, div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Inline, PanelKind},
    editor::{Act, By, Holder, NewBlock, Spot, TableAct, TextKind},
};

use super::{Command, RichText, Step, is_table};
use crate::theme::ActiveRoles;

/// How many emoji are offered at a time, and how many are remembered.
const MOST: usize = 20;

pub enum Adds {
    Act(fn() -> Act),
    Table(TableAct),
    Date,
    Status,
    Link,
    Emoji,
}

pub struct Insert {
    pub name: &'static str,
    pub icon: IconName,
    /// Other words for it, which find it too.
    words: &'static str,
    /// The Markdown that does the same.
    hint: &'static str,
    pub adds: Adds,
}

const fn insert(
    name: &'static str,
    icon: IconName,
    words: &'static str,
    hint: &'static str,
    adds: Adds,
) -> Insert {
    Insert {
        name,
        icon,
        words,
        hint,
        adds,
    }
}

/// In Jira's order.
pub static INSERTS: [Insert; 25] = {
    use Adds::Act as Do;
    [
        insert(
            "Action item",
            IconName::SquareCheck,
            "task to do checkbox",
            "[]",
            Do(|| Act::Wrap(Some(Holder::Tasks))),
        ),
        insert(
            "Table",
            IconName::Table,
            "grid rows columns",
            "",
            Do(|| {
                Act::InsertBlock(NewBlock::Table {
                    rows: 3,
                    columns: 3,
                })
            }),
        ),
        insert(
            "Bullet list",
            IconName::List,
            "unordered points",
            "-",
            Do(|| Act::Wrap(Some(Holder::Bullets))),
        ),
        insert(
            "Numbered list",
            IconName::ListOrdered,
            "ordered",
            "1.",
            Do(|| Act::Wrap(Some(Holder::Numbers { first: 1 }))),
        ),
        insert(
            "Heading 1",
            IconName::Heading1,
            "title h1",
            "#",
            Do(|| Act::Kind(TextKind::Heading(1))),
        ),
        insert(
            "Heading 2",
            IconName::Heading2,
            "title h2",
            "##",
            Do(|| Act::Kind(TextKind::Heading(2))),
        ),
        insert(
            "Heading 3",
            IconName::Heading3,
            "title h3",
            "###",
            Do(|| Act::Kind(TextKind::Heading(3))),
        ),
        insert(
            "Heading 4",
            IconName::Heading4,
            "title h4",
            "####",
            Do(|| Act::Kind(TextKind::Heading(4))),
        ),
        insert(
            "Heading 5",
            IconName::Heading5,
            "title h5",
            "#####",
            Do(|| Act::Kind(TextKind::Heading(5))),
        ),
        insert(
            "Heading 6",
            IconName::Heading6,
            "title h6",
            "######",
            Do(|| Act::Kind(TextKind::Heading(6))),
        ),
        insert(
            "Quote",
            IconName::TextQuote,
            "blockquote citation",
            ">",
            Do(|| Act::Wrap(Some(Holder::Quote))),
        ),
        insert(
            "Code block",
            IconName::Code,
            "snippet program",
            "```",
            Do(|| Act::InsertBlock(NewBlock::Code)),
        ),
        insert(
            "Info panel",
            IconName::Info,
            "message box blue",
            "",
            Do(|| Act::InsertBlock(NewBlock::Panel(PanelKind::Info))),
        ),
        insert(
            "Note panel",
            IconName::StickyNote,
            "message box purple",
            "",
            Do(|| Act::InsertBlock(NewBlock::Panel(PanelKind::Note))),
        ),
        insert(
            "Success panel",
            IconName::CircleCheck,
            "message box green tip",
            "",
            Do(|| Act::InsertBlock(NewBlock::Panel(PanelKind::Success))),
        ),
        insert(
            "Warning panel",
            IconName::TriangleAlert,
            "message box yellow",
            "",
            Do(|| Act::InsertBlock(NewBlock::Panel(PanelKind::Warning))),
        ),
        insert(
            "Error panel",
            IconName::CircleX,
            "message box red",
            "",
            Do(|| Act::InsertBlock(NewBlock::Panel(PanelKind::Error))),
        ),
        insert(
            "Expand",
            IconName::ChevronsUpDown,
            "collapse fold details accordion",
            "",
            Do(|| Act::InsertBlock(NewBlock::Expand)),
        ),
        insert(
            "Divider",
            IconName::Minus,
            "horizontal rule line",
            "---",
            Do(|| Act::InsertBlock(NewBlock::Rule)),
        ),
        insert(
            "Date",
            IconName::Calendar,
            "day calendar today",
            "",
            Adds::Date,
        ),
        insert("Status", IconName::Tag, "label lozenge", "", Adds::Status),
        insert(
            "Emoji",
            IconName::FaceSlightlySmiling,
            "smiley picture",
            ":",
            Adds::Emoji,
        ),
        insert(
            "Link",
            IconName::Link,
            "url web address",
            "[]()",
            Adds::Link,
        ),
        insert(
            "Decision",
            IconName::Milestone,
            "decide agreed",
            "<>",
            Do(|| Act::Wrap(Some(Holder::Decisions))),
        ),
        insert(
            "Normal text",
            IconName::Pilcrow,
            "paragraph",
            "",
            Do(|| Act::Kind(TextKind::Paragraph)),
        ),
    ]
};

/// The same as the menu of a cell, for who has no mouse.
static IN_A_TABLE: [Insert; 9] = {
    use IconName::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Delete, Table};
    use TableAct::*;
    const fn row(name: &'static str, icon: IconName, act: TableAct) -> Insert {
        insert(name, icon, "table", "", Adds::Table(act))
    }
    [
        row("Insert row above", ArrowUp, RowAbove),
        row("Insert row below", ArrowDown, RowBelow),
        row("Header row", Table, HeaderRow),
        row("Delete row", Delete, DeleteRow),
        row("Insert column left", ArrowLeft, ColumnLeft),
        row("Insert column right", ArrowRight, ColumnRight),
        row("Header column", Table, HeaderColumn),
        row("Delete column", Delete, DeleteColumn),
        row("Delete table", Delete, DeleteTable),
    ]
};

/// The emoji that were used last, the newest first.
// ponytail: only until Jirst closes. B42 has a store to keep them in.
#[derive(Default)]
struct Used(VecDeque<&'static Emoji>);

impl Global for Used {}

#[derive(Clone, Copy)]
pub enum Choice {
    Insert(&'static Insert),
    Emoji(&'static Emoji),
}

/// The list under the caret.
pub struct Suggest {
    /// Where its sign is.
    from: Spot,
    pub choices: Vec<Choice>,
    pub chosen: usize,
    scroll: ScrollHandle,
}

/// What fits what was typed. Names that start with it come first.
fn inserts(typed: &str, in_table: bool) -> Vec<Choice> {
    let typed = typed.trim().to_lowercase();
    let rank = |it: &Insert| {
        let name = it.name.to_lowercase();
        let starts = |text: &str| text.split(' ').any(|word| word.starts_with(&typed));
        match () {
            () if name.starts_with(&typed) => Some(0),
            () if starts(&name) => Some(1),
            () if starts(it.words) => Some(2),
            () if name.contains(&typed) => Some(3),
            () => None,
        }
    };
    let table = IN_A_TABLE.iter().filter(|_| in_table);
    let mut found: Vec<_> = INSERTS
        .iter()
        .chain(table)
        .filter_map(|it| Some((rank(it)?, it)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found
        .into_iter()
        .map(|(_, it)| Choice::Insert(it))
        .collect()
}

fn emoji(typed: &str, cx: &App) -> Vec<Choice> {
    let typed = typed.to_lowercase();
    let used = cx.try_global::<Used>();
    let used: Vec<&'static Emoji> = used
        .map(|used| used.0.iter().copied().collect())
        .unwrap_or_default();
    let rank = |it: &'static Emoji| {
        let mut codes = it.shortcodes();
        let place = if codes.clone().any(|code| code == typed) {
            0
        } else if codes.clone().any(|code| code.starts_with(&typed)) {
            1
        } else if codes.any(|code| code.contains(&typed))
            || it.name().contains(&typed.replace('_', " "))
        {
            2
        } else {
            return None;
        };
        let last = used.iter().position(|other| *other == it);
        Some((last.unwrap_or(MOST), place))
    };
    let mut found: Vec<_> = emojis::iter()
        .filter_map(|it| Some((rank(it)?, it)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.truncate(MOST);
    found.into_iter().map(|(_, it)| Choice::Emoji(it)).collect()
}

impl RichText {
    /// Looks at what is right before the caret, after every change.
    pub fn find_suggestions(&mut self, cx: &mut Context<Self>) {
        let was = self.suggest.take();
        // An input method shows a list of its own.
        if self.about.plain || self.editor.composing().is_some() {
            return;
        }
        let in_table = self.around().iter().any(|node| is_table(node));
        let slash = self.editor.typed_before('/');
        let has_slash = slash.is_some();
        let slash = slash
            .map(|(from, typed)| (from, inserts(&typed, in_table)))
            // A path before it isn't a reason to have no emoji.
            .filter(|(_, choices)| !choices.is_empty());
        let found = slash.or_else(|| {
            let (from, typed) = self.editor.typed_before(':')?;
            // A colon alone is only a colon, until it's asked for.
            let asked = was.as_ref().is_some_and(|was| was.from == from);
            let choices = if typed.is_empty() && !asked && self.asked_emoji != Some(from) {
                Vec::new()
            } else {
                emoji(&typed, cx)
            };
            Some((from, choices))
        });
        let Some((from, choices)) = found else {
            // What was closed stays closed, also while nothing in it matches.
            if !has_slash {
                self.dismissed = None;
            }
            return;
        };
        if choices.is_empty() || self.dismissed == Some(from) {
            return;
        }
        self.suggest = Some(Suggest {
            from,
            choices,
            chosen: 0,
            scroll: ScrollHandle::new(),
        });
    }

    /// The keys that the list takes. Says whether it did.
    pub fn run_in_suggestions(
        &mut self,
        command: &Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(suggest) = &mut self.suggest else {
            return false;
        };
        let count = suggest.choices.len();
        match command {
            Command::Move {
                to: Step::Row { down },
                select: false,
            } => {
                let step = if *down { 1 } else { count - 1 };
                suggest.chosen = (suggest.chosen + step) % count;
                suggest.scroll.scroll_to_item(suggest.chosen);
                cx.notify();
            }
            Command::Enter | Command::Tab { back: false } => {
                let chosen = suggest.chosen;
                self.choose(chosen, window, cx);
            }
            Command::Escape => {
                self.dismissed = Some(suggest.from);
                self.suggest = None;
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggest) = self.suggest.take() else {
            return;
        };
        match suggest.choices.get(index) {
            Some(Choice::Insert(insert)) => self.add(&insert.adds, Some(suggest.from), window, cx),
            Some(Choice::Emoji(emoji)) => {
                let used = &mut cx.default_global::<Used>().0;
                used.retain(|other| other != emoji);
                used.push_front(emoji);
                used.truncate(MOST);
                let act = Act::Insert(Inline::Emoji(emoji.as_str().into()));
                self.change(window, cx, |editor| editor.act_over(suggest.from, act));
            }
            None => {}
        }
    }

    /// Inserts something. What was typed to find it, from `over` to the caret, goes away.
    pub fn add(
        &mut self,
        adds: &Adds,
        over: Option<Spot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = match adds {
            Adds::Act(act) => act(),
            Adds::Table(act) => Act::Table(*act),
            Adds::Date => Act::Insert(Inline::Date(chrono::Local::now().date_naive())),
            Adds::Status => Act::Insert(Inline::Status {
                text: "Status".into(),
                colour: "neutral".into(),
            }),
            // Only takes away what was typed. The rest comes after.
            Adds::Link | Adds::Emoji => Act::PastePlain(String::new()),
        };
        match over {
            Some(from) => self.change(window, cx, |editor| editor.act_over(from, act)),
            None if matches!(adds, Adds::Link | Adds::Emoji) => {}
            None => self.act(act, window, cx),
        }
        match adds {
            Adds::Act(_) | Adds::Table(_) => {}
            Adds::Link => self.open_link(window, cx),
            Adds::Emoji => {
                let before = self
                    .editor
                    .step(self.editor.selection().head, By::Letter, false);
                let text = self
                    .text(before.text)
                    .map(|it| it.line.text[before.at..].chars().next());
                let is_letter = matches!(text, Some(Some(letter)) if !letter.is_whitespace())
                    && before != self.editor.selection().head;
                self.asked_emoji = Some(Spot {
                    at: self.editor.selection().head.at + usize::from(is_letter),
                    ..self.editor.selection().head
                });
                let sign = if is_letter { " :" } else { ":" };
                self.act(Act::Type(sign.into()), window, cx);
            }
            Adds::Date | Adds::Status => {
                let head = self.editor.selection().head;
                let atom = self.editor.step(head, By::Letter, false);
                self.press_atom(atom, window, cx);
            }
        }
    }

    pub fn draw_suggestions(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let suggest = self.suggest.as_ref()?;
        let roles = cx.roles();
        let caret = self.last_caret?;
        let rows = suggest.choices.iter().enumerate().map(|(index, choice)| {
            let is_chosen = index == suggest.chosen;
            let (sign, name, hint) = match choice {
                Choice::Insert(it) => {
                    let icon = Icon::new(it.icon).size_4();
                    let icon = icon.text_color(roles.text_muted);
                    (
                        icon.into_any_element(),
                        SharedString::from(it.name),
                        it.hint,
                    )
                }
                Choice::Emoji(it) => {
                    let name = it.shortcode().unwrap_or(it.name());
                    let sign = div().child(it.as_str()).into_any_element();
                    (sign, format!(":{name}:").into(), "")
                }
            };
            h_flex()
                .id(("suggestion", index))
                .role(Role::ListBoxOption)
                .aria_label(name.clone())
                .aria_selected(is_chosen)
                .when(is_chosen, |row| {
                    row.bg(roles.selected).aria_active_descendant()
                })
                .h_8()
                .px_2()
                .gap_2()
                .flex_shrink_0()
                .rounded(cx.theme().radius)
                .cursor_pointer()
                // One row is on, for the mouse and the keyboard together. A list that opens under a
                // mouse that lies still doesn't change.
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(suggest) = &mut this.suggest
                        && suggest.chosen != index
                    {
                        suggest.chosen = index;
                        cx.notify();
                    }
                }))
                .child(h_flex().w_5().justify_center().child(sign))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(div().text_xs().text_color(roles.text_muted).child(hint))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx)))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let list = v_flex()
            .id("suggestions")
            .role(Role::ListBox)
            .aria_label("Suggestions")
            .occlude()
            .popover_style(cx)
            .w(px(280.))
            .max_h(px(312.))
            .p_1()
            .text_sm()
            .overflow_y_scroll()
            .track_scroll(&suggest.scroll)
            // The focus stays in the text.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(rows)
            .test_support();
        let list = anchored()
            .attach(caret, gpui_kit::Anchor::BottomLeft)
            .offset(gpui_kit::point(px(0.), px(4.)))
            .child(list);
        Some(deferred(list).with_priority(1))
    }
}
