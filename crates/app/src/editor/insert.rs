//! What `/` and `:` offer while you type, and the same things behind the "+" of the toolbar.

use std::{
    cell::Cell,
    collections::{HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::NaiveDate;
use emojis::Emoji;
use gpui_kit::{
    App, Context, DispatchPhase, Global, IntoElement, MouseButton, MouseMoveEvent, Role,
    ScrollHandle, SharedString, Task, Window, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt, layer_priority},
    canvas,
    component::{ActiveTheme, Icon, ThemeStyled, h_flex, tooltip::Tooltip, v_flex},
    deferred, div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Align, Inline, Macro, PanelKind, Width},
    api::ApiError,
    editor::{Act, By, Holder, NewBlock, Spot, TableAct, TextKind},
    edits::Person,
    templates::Template,
    wiki::{edits::templates::variable, macros::forms::Offer, templates::Kind},
};

use super::{
    Command, RichText, RichTextEvent, Step, Wants, block_menu::PageAct, columns::LAYOUTS, is_table,
    templates,
};
use crate::{
    agents::{AGENT, is_agent},
    panel::{day_text, rich_text::Open},
    theme::ActiveRoles,
    ui::{LONG_NAME, enter_bar, person},
};

/// How many emoji are offered at a time, and how many are remembered.
const MOST: usize = 20;
/// How long after the last key Jira is asked for people.
const REST: Duration = Duration::from_millis(250);

pub enum Adds {
    Act(fn() -> Act),
    /// Something with the table that the caret is in.
    Run(Command),
    Date,
    Status,
    Link,
    Mention,
    Emoji,
    /// Everything in here, with a search.
    Any,
    Templates,
    /// All macros, with a search.
    Macros,
    /// These are for pages.
    Files,
    FilesOfPage,
    /// Only Jira can make one.
    Synced,
    /// What a template asks who starts from it.
    Variable,
    /// Words in a template that go away when someone types there.
    Instruction,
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

impl Insert {
    pub const fn new(
        name: &'static str,
        icon: IconName,
        words: &'static str,
        adds: Adds,
    ) -> Insert {
        insert(name, icon, words, "", adds)
    }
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
pub static INSERTS: [Insert; 34] = {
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
            "Table of another size",
            IconName::Table,
            "grid rows columns",
            "",
            Adds::Run(Command::TableSize),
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
            "Mention",
            IconName::AtSign,
            "person people name",
            "@",
            Adds::Mention,
        ),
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
            "Picture, film or file",
            IconName::Image,
            "image photo video media attachment upload document",
            "",
            Adds::Files,
        ),
        insert(
            "File of this page",
            IconName::Paperclip,
            "picture image attachment again",
            "",
            Adds::FilesOfPage,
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
        insert(
            "Templates",
            IconName::LayoutGrid,
            "start example decision status meeting bug release",
            "",
            Adds::Templates,
        ),
        insert(
            "Macro",
            IconName::Puzzle,
            "app extension toc list report excerpt video",
            "",
            Adds::Macros,
        ),
        insert(
            "Create synced block in browser",
            IconName::RefreshCw,
            "sync share reuse",
            "",
            Adds::Synced,
        ),
        insert(
            "Variable",
            IconName::TextCursorInput,
            "template field form ask answer",
            "",
            Adds::Variable,
        ),
        insert(
            "Instruction",
            IconName::MessageSquareText,
            "template placeholder hint explain",
            "",
            Adds::Instruction,
        ),
    ]
};

/// The same as the menus of a table, for who has no mouse.
static IN_A_TABLE: [Insert; 31] = {
    use IconName::{
        ArrowDown, ArrowDownWideNarrow, ArrowLeft, ArrowRight, ArrowUp, ChartColumn,
        ChevronsLeftRight, CopyPlus, Delete, Equal, GitMerge, ListOrdered, Palette, Table,
    };
    use TableAct::*;
    const fn row(name: &'static str, icon: IconName, act: TableAct) -> Insert {
        run(name, icon, "table", Command::Table(act))
    }
    const fn run(
        name: &'static str,
        icon: IconName,
        words: &'static str,
        command: Command,
    ) -> Insert {
        insert(name, icon, words, "", Adds::Run(command))
    }
    const fn wide(name: &'static str, to: Option<Width>) -> Insert {
        run(
            name,
            ChevronsLeftRight,
            "table size",
            Command::TableWidth(to),
        )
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
        row("Copy row", CopyPlus, CopyRow),
        row("Move row up", ArrowUp, RowUp),
        row("Move row down", ArrowDown, RowDown),
        row("Copy column", CopyPlus, CopyColumn),
        row("Move column left", ArrowLeft, ColumnBack),
        row("Move column right", ArrowRight, ColumnOn),
        row(
            "Sort A to Z",
            ArrowDownWideNarrow,
            Sort { descending: false },
        ),
        row(
            "Sort Z to A",
            ArrowDownWideNarrow,
            Sort { descending: true },
        ),
        row("Merge cells", GitMerge, Merge),
        row("Split cell", IconName::Split, TableAct::Split),
        row("Numbered rows", ListOrdered, Numbered),
        run(
            "Cell colour",
            Palette,
            "table background color",
            Command::CellColour,
        ),
        run(
            "Make a chart",
            ChartColumn,
            "graph pie bar line",
            Command::MakeChart,
        ),
        run(
            "Column width",
            ChevronsLeftRight,
            "table size pixels",
            Command::ColumnWidth,
        ),
        run(
            "Equal column widths",
            Equal,
            "table distribute",
            Command::EqualColumns,
        ),
        row("Keep column widths", ChevronsLeftRight, Fixed),
        wide("Table as wide as the text", Some(Width::Text)),
        wide("Wide table", Some(Width::Wide)),
        wide("Full width table", Some(Width::Full)),
        wide("Table width", None),
        run(
            "Align table left",
            Table,
            "",
            Command::TableAlign(Align::Start),
        ),
        run(
            "Align table in the middle",
            Table,
            "centre center",
            Command::TableAlign(Align::Center),
        ),
    ]
};

/// The emoji that were used last, the newest first.
// ponytail: only until Jirst closes. A setting can keep them when someone misses that.
#[derive(Default)]
struct Used(VecDeque<&'static Emoji>);

impl Global for Used {}

/// Something that `/` finds. A feature adds a line.
pub struct Source {
    /// Whether it is there without a letter behind the `/`.
    pub at_once: bool,
    pub choices: fn(&RichText, &App) -> Vec<Choice>,
}

pub const SOURCES: &[Source] = &[
    Source {
        at_once: true,
        choices: |text, _| {
            let all = INSERTS.iter().filter(|it| text.can_add(it));
            all.map(Choice::Insert).collect()
        },
    },
    Source {
        at_once: true,
        choices: |text, _| {
            let all = LAYOUTS.iter().map(|it| &it.insert);
            let all = all.filter(|it| text.can_add(it));
            all.map(Choice::Insert).collect()
        },
    },
    Source {
        at_once: true,
        choices: |text, _| match text.around().iter().any(|node| is_table(node)) {
            true => {
                let all = IN_A_TABLE.iter().filter(|it| text.can_add(it));
                all.map(Choice::Insert).collect()
            }
            false => Vec::new(),
        },
    },
    Source {
        at_once: false,
        choices: |text, _| {
            let all = text.macro_offers().into_iter();
            all.map(Choice::Macro).collect()
        },
    },
    Source {
        at_once: false,
        choices: |_, cx| {
            let own = templates::own(cx).unwrap_or_default();
            let all = own.iter().chain(templates::from_jirst()).cloned();
            all.map(Choice::Template).collect()
        },
    },
];

/// On a page the list has these headings, as long as nothing is typed to search in it.
const GROUPS: [(&str, &[&str]); 5] = [
    (
        "Text",
        &[
            "Normal text",
            "Heading 1",
            "Heading 2",
            "Heading 3",
            "Heading 4",
            "Heading 5",
            "Heading 6",
            "Bullet list",
            "Numbered list",
            "Action item",
            "Decision",
            "Quote",
            "Code block",
            "Divider",
        ],
    ),
    (
        "Pictures, files and links",
        &["Picture, film or file", "File of this page", "Link"],
    ),
    ("In the line", &["Date", "Status", "Mention", "Emoji"]),
    (
        "Boxes, tables and columns",
        &[
            "Table",
            "Table of another size",
            "Info panel",
            "Note panel",
            "Success panel",
            "Warning panel",
            "Error panel",
            "Expand",
        ],
    ),
    (
        "More",
        &[
            "Variable",
            "Instruction",
            "Macro",
            "Templates",
            "Create synced block in browser",
        ],
    ),
];

/// Its group, its place in there, and the heading above it.
pub(super) fn group_of(insert: &Insert) -> (usize, usize, &'static str) {
    if let Adds::Run(Command::Page(PageAct::Layout(_))) = insert.adds {
        return (3, usize::MAX, GROUPS[3].0);
    }
    let found = GROUPS
        .iter()
        .enumerate()
        .find_map(|(group, (heading, names))| {
            let place = names.iter().position(|it| *it == insert.name)?;
            Some((group, place, *heading))
        });
    // The caret is in a table.
    found.unwrap_or((GROUPS.len(), 0, "This table"))
}

type Find = dyn Fn(&str) -> Result<Vec<Person>, ApiError> + Send + Sync;

/// Who can be mentioned.
#[derive(Clone)]
pub struct Mentionable {
    /// Who Jirst knows: first the people on this work item, then the others in its space.
    pub known: Rc<[Person]>,
    /// Asks Jira, in the background.
    pub find: Arc<Find>,
}

/// A question to Jira about a mention that is being typed.
pub struct Asked {
    /// Where the `@` is, and what came after it.
    from: Spot,
    typed: String,
    /// `None` until Jira answers.
    answer: Option<Result<(), ApiError>>,
    /// From the answer. Until then, those of the answer before it that still fit.
    people: Vec<Person>,
    _asking: Task<()>,
}

#[derive(Clone)]
pub enum Choice {
    Insert(&'static Insert),
    Emoji(&'static Emoji),
    Person(Person),
    Template(Template),
    Macro(Offer),
    Day(&'static str, NaiveDate),
}

/// The list under the caret.
pub struct Suggest {
    /// Where its sign is.
    from: Spot,
    /// Can be empty when there is a note.
    pub choices: Vec<Choice>,
    /// Below them, such as why there aren't more.
    pub note: Option<&'static str>,
    pub chosen: usize,
    /// The mouse is on the list, so an answer waits: no row moves under it.
    pointed: Rc<Cell<bool>>,
    scroll: ScrollHandle,
}

/// One line each, so that one can take the place of another.
pub fn only_known(error: &ApiError) -> &'static str {
    match error {
        ApiError::Offline => "No connection: only people Jirst knows",
        _ => "Jira error: only people Jirst knows",
    }
}

/// What fits what was typed after `/`.
fn inserts(typed: &str, text: &RichText, cx: &App) -> Vec<Choice> {
    let is_all = typed.trim().is_empty();
    let sources = SOURCES.iter().filter(|it| it.at_once || !is_all);
    let all = sources.flat_map(|it| (it.choices)(text, cx));
    let mut found = that_fit(typed, all);
    if is_all && text.is_on_page() {
        found.sort_by_key(|it| match it {
            Choice::Insert(it) => {
                let (group, place, _) = group_of(it);
                (group, place)
            }
            _ => (usize::MAX, 0),
        });
    }
    found
}

/// What fits what was typed after `//`. All of it is in one list, so there is no search.
fn days(typed: &str) -> Vec<Choice> {
    let today = chrono::Local::now().date_naive();
    let day = |name, days| Choice::Day(name, today + chrono::Days::new(days));
    let another = INSERTS.iter().find(|it| matches!(it.adds, Adds::Date));
    let all = [
        day("Today", 0),
        day("Tomorrow", 1),
        day("In a week", 7),
        day("In two weeks", 14),
    ];
    let mut found = that_fit(typed, all.into_iter());
    // It opens the calendar.
    if typed.trim().is_empty() {
        found.extend(another.map(Choice::Insert));
    }
    found
}

/// Names that start with it come first.
fn that_fit(typed: &str, all: impl Iterator<Item = Choice>) -> Vec<Choice> {
    let typed = typed.trim().to_lowercase();
    let rank = |name: &str, words: &str| {
        let name = name.to_lowercase();
        let starts = |text: &str| text.split(' ').any(|word| word.starts_with(&typed));
        match () {
            () if name.starts_with(&typed) => Some(0),
            () if starts(&name) => Some(1),
            () if starts(words) => Some(2),
            () if name.contains(&typed) => Some(3),
            () => None,
        }
    };
    let mut found: Vec<_> = all
        .filter_map(|it| {
            let rank = match &it {
                Choice::Insert(it) => rank(it.name, it.words),
                Choice::Template(it) => rank(&it.name, ""),
                Choice::Macro(it) => rank(it.about.name, &it.does.to_lowercase()),
                Choice::Day(name, _) => rank(name, ""),
                Choice::Emoji(_) | Choice::Person(_) => None,
            };
            Some((rank?, it))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, it)| it).collect()
}

fn emoji(typed: &str, cx: &App) -> Vec<Choice> {
    let found = find_emoji(typed, cx).into_iter();
    found.map(Choice::Emoji).collect()
}

/// Emoji with this in their name, those that were used last first.
pub fn find_emoji(typed: &str, cx: &App) -> Vec<&'static Emoji> {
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
    found.into_iter().map(|(_, it)| it).collect()
}

fn people(found: Vec<Person>) -> Vec<Choice> {
    found.into_iter().map(Choice::Person).collect()
}

/// Whether a word of the name starts with this.
pub fn is_called(person: &Person, typed: &str) -> bool {
    format!(" {}", person.name.to_lowercase()).contains(&format!(" {typed}"))
}

impl RichText {
    pub(super) fn can_have_table(&self) -> bool {
        self.editor.can_insert(NewBlock::Table {
            rows: 3,
            columns: 3,
        })
    }

    pub fn can_add(&self, insert: &Insert) -> bool {
        match insert.adds {
            Adds::Mention => self.about.people.is_some(),
            Adds::Macros => !self.macro_offers().is_empty(),
            Adds::Synced => self.about.pictures.has_page.get(),
            Adds::Files | Adds::FilesOfPage => self.is_on_page(),
            Adds::Variable | Adds::Instruction => self.about.template,
            // No expand in a macro, and no table in a cell.
            Adds::Act(act) => match act() {
                Act::InsertBlock(block) => self.editor.can_insert(block),
                _ => true,
            },
            Adds::Run(Command::TableSize) => self.can_have_table(),
            Adds::Run(Command::Page(PageAct::Layout(at))) => {
                let widths = LAYOUTS[at].widths.to_vec();
                self.is_on_page()
                    && (self.editor.layout_here().is_some()
                        || self.editor.can_insert(NewBlock::Layout(widths)))
            }
            // Only Confluence has these.
            Adds::Run(
                Command::MakeChart
                | Command::ColumnWidth
                | Command::EqualColumns
                | Command::TableWidth(_)
                | Command::TableAlign(_)
                | Command::Table(TableAct::Fixed),
            ) => self.about.page,
            _ => true,
        }
    }

    pub(super) fn has_selection(&self) -> bool {
        let selection = self.editor.selection();
        selection.anchor != selection.head
    }

    /// An answer that is still on its way doesn't open them again.
    pub fn close_suggestions(&mut self) {
        self.suggest = None;
        self.asked = None;
    }

    /// Looks at what is right before the caret, after every change.
    pub fn find_suggestions(&mut self, cx: &mut Context<Self>) {
        let was = self.suggest.take();
        let asked = self.asked.take();
        // An input method shows a list of its own.
        if self.about.plain || self.editor.composing().is_some() {
            return;
        }
        if self.is_on_page()
            && let Some((from, choices)) = self.after_other_signs()
        {
            if self.dismissed != Some(from) {
                self.offer(from, choices, None);
            }
            return;
        }
        let slash = self.editor.typed_before('/');
        let has_slash = slash.is_some();
        let slash = slash
            .map(|(from, typed)| (from, inserts(&typed, self, cx)))
            // A path before it isn't a reason to have no emoji.
            .filter(|(_, choices)| !choices.is_empty());
        let mut note = None;
        let found = slash.or_else(|| {
            let Some((from, typed)) = self.editor.typed_before(':') else {
                let (from, typed) = self.editor.typed_before('@')?;
                let (choices, about) = self.mentions(from, &typed, asked, cx)?;
                note = about;
                return Some((from, choices));
            };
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
        if self.dismissed == Some(from) {
            self.asked = None;
            return;
        }
        if choices.is_empty() && note.is_none() {
            return;
        }
        self.offer(from, choices, note);
    }

    /// The signs of Confluence that Jira doesn't have: `//` for a date and `{` for a macro. A brace
    /// alone is only a brace.
    fn after_other_signs(&self) -> Option<(Spot, Vec<Choice>)> {
        let has_any = |found: &(Spot, Vec<Choice>)| !found.1.is_empty();
        let day = self.editor.typed_after("//");
        let day = day.map(|(from, typed)| (from, days(&typed)));
        day.filter(has_any).or_else(|| {
            let (from, typed) = self.editor.typed_after("{")?;
            let typed = Some(typed).filter(|it| !it.trim().is_empty())?;
            let all = self.macro_offers().into_iter().map(Choice::Macro);
            Some((from, that_fit(&typed, all))).filter(has_any)
        })
    }

    fn offer(&mut self, from: Spot, choices: Vec<Choice>, note: Option<&'static str>) {
        self.suggest = Some(Suggest {
            from,
            choices,
            note,
            chosen: 0,
            pointed: Rc::default(),
            scroll: ScrollHandle::new(),
        });
    }

    /// The people that fit, and a line about them. Those we know come first, and those of Jira
    /// below them, so nothing moves under the pointer.
    fn mentions(
        &mut self,
        from: Spot,
        typed: &str,
        before: Option<Asked>,
        cx: &mut Context<Self>,
    ) -> Option<(Vec<Choice>, Option<&'static str>)> {
        let Mentionable { known, find } = self.about.people.clone()?;
        let typed = typed.trim().to_lowercase();
        let known = known.iter().filter(|it| is_called(it, &typed));
        let mut found: Vec<Person> = known.take(MOST).cloned().collect();
        let before = before.filter(|it| it.from == from);
        // Longer than a text that nobody was found for, so it is no name.
        let is_no_name = before.as_ref().is_some_and(|it| {
            matches!(it.answer, Some(Ok(())))
                && it.people.is_empty()
                && typed.starts_with(&it.typed)
        });
        let asked = match before {
            Some(before) if before.typed == typed || (is_no_name && found.is_empty()) => before,
            // Jira gives nobody for nothing.
            _ if typed.is_empty() => return Some((people(found), None)),
            before => {
                let mut people = before.map(|it| it.people).unwrap_or_default();
                people.retain(|it| is_called(it, &typed));
                Asked {
                    from,
                    _asking: self.ask_people(find, typed.clone(), cx),
                    typed: typed.clone(),
                    answer: None,
                    people,
                }
            }
        };
        let mut seen: HashSet<String> = found.iter().map(|it| it.id.clone()).collect();
        for person in &asked.people {
            if seen.insert(person.id.clone()) {
                found.push(person.clone());
            } else if let Some(known) = found.iter_mut().find(|it| it.id == person.id) {
                // The local copy doesn't have these.
                known.email = known.email.take().or(person.email.clone());
            }
        }
        // Someone who writes "@home is where" isn't looking for anybody.
        let is_one_word = !typed.contains(char::is_whitespace);
        let note = match &asked.answer {
            _ if found.is_empty() && !is_one_word => None,
            None => Some("Looking in Jira…"),
            Some(Err(error)) => Some(only_known(error)),
            Some(Ok(())) if found.is_empty() => Some("Nobody found"),
            Some(Ok(())) => None,
        };
        self.asked = Some(asked);
        Some((people(found), note))
    }

    fn ask_people(&self, find: Arc<Find>, text: String, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let answer = cx.background_spawn(async move { find(&text) }).await;
            let _ = this.update(cx, |this, cx| this.answered(answer, cx));
        })
    }

    /// Only for the last question: a new one takes the place of its task.
    fn answered(&mut self, answer: Result<Vec<Person>, ApiError>, cx: &mut Context<Self>) {
        let Some(asked) = &mut self.asked else {
            return;
        };
        asked.answer = Some(match answer {
            Ok(mut new) => {
                new.truncate(MOST);
                let place = |it: &Person| asked.people.iter().position(|old| old.id == it.id);
                new.sort_by_key(|it| place(it).unwrap_or(MOST));
                asked.people = new;
                Ok(())
            }
            Err(error) => Err(error),
        });
        if let Some(suggest) = &mut self.suggest
            && suggest.pointed.get()
            && !suggest.choices.is_empty()
        {
            // There is a line already, so another one moves nothing.
            let shown = |person: &Person| {
                let mut all = suggest.choices.iter().filter_map(|it| match it {
                    Choice::Person(it) => Some(it),
                    _ => None,
                });
                // An address that says which of two people it is, is news too.
                let is_double = all
                    .clone()
                    .any(|it| it.name == person.name && it.id != person.id);
                let is_shown = |it: &Person| it.email.is_some() || person.email.is_none();
                all.any(|it| it.id == person.id && (!is_double || is_shown(it)))
            };
            suggest.note = Some(match &asked.answer {
                Some(Err(error)) => only_known(error),
                _ if asked.people.iter().all(shown) => "Nobody else found",
                _ => "Move away to see more from Jira",
            });
            return cx.notify();
        }
        self.show_answer(cx);
    }

    /// The list with what Jira said. The same person stays chosen.
    fn show_answer(&mut self, cx: &mut Context<Self>) {
        if self.asked.is_none() {
            return;
        }
        let was = self.suggest.as_ref().map(|it| {
            let chosen = match it.choices.get(it.chosen) {
                Some(Choice::Person(person)) => Some(person.id.clone()),
                _ => None,
            };
            (chosen, it.scroll.clone(), it.pointed.clone())
        });
        self.find_suggestions(cx);
        if let (Some(suggest), Some((Some(id), scroll, pointed))) = (&mut self.suggest, was) {
            let is_it = |it: &Choice| matches!(it, Choice::Person(person) if person.id == id);
            suggest.chosen = suggest.choices.iter().position(is_it).unwrap_or(0);
            suggest.scroll = scroll;
            suggest.pointed = pointed;
        }
        cx.notify();
    }

    /// The keys that the list takes. Says whether it did.
    pub fn run_in_suggestions(
        &mut self,
        command: &Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(command, Command::Move { .. })
            && self.suggest.as_ref().is_some_and(|it| it.pointed.get())
        {
            self.show_answer(cx);
        }
        let Some(suggest) = &mut self.suggest else {
            return false;
        };
        let count = suggest.choices.len();
        match command {
            Command::Escape => {
                self.dismissed = Some(suggest.from);
                self.close_suggestions();
                cx.notify();
            }
            // There is only a note.
            _ if count == 0 => return false,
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
            Some(Choice::Macro(offer)) => self.add_macro(offer, Some(suggest.from), window, cx),
            Some(Choice::Person(Person { id, name, .. })) => {
                let act = Act::Insert(Inline::Mention {
                    id: id.clone(),
                    name: format!("@{name}"),
                });
                self.change(window, cx, |editor| editor.act_over(suggest.from, act));
            }
            Some(Choice::Emoji(emoji)) => {
                let used = &mut cx.default_global::<Used>().0;
                used.retain(|other| other != emoji);
                used.push_front(emoji);
                used.truncate(MOST);
                let act = Act::Insert(Inline::Emoji(emoji.as_str().into()));
                self.change(window, cx, |editor| editor.act_over(suggest.from, act));
            }
            Some(Choice::Day(_, day)) => {
                let act = Act::Insert(Inline::Date(*day));
                self.change(window, cx, |editor| editor.act_over(suggest.from, act));
            }
            Some(Choice::Template(it)) => {
                let act = Act::Paste(templates::nodes(&it.document));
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
            Adds::Act(act) => match act() {
                // On a page it goes around what is selected.
                Act::InsertBlock(NewBlock::Expand) if self.about.page && self.has_selection() => {
                    let title = String::new();
                    Act::Wrap(Some(Holder::Expand { title }))
                }
                act => act,
            },
            Adds::Date => Act::Insert(Inline::Date(chrono::Local::now().date_naive())),
            Adds::Status => Act::Insert(Inline::Status {
                text: "Status".into(),
                colour: "neutral".into(),
            }),
            // Only takes away what was typed. The rest comes after.
            _ => Act::PastePlain(String::new()),
        };
        match over {
            Some(from) => self.change(window, cx, |editor| editor.act_over(from, act)),
            None if matches!(
                adds,
                Adds::Link
                    | Adds::Mention
                    | Adds::Emoji
                    | Adds::Any
                    | Adds::Templates
                    | Adds::Macros
                    | Adds::Synced
                    | Adds::Run(_)
                    | Adds::Files
                    | Adds::FilesOfPage
                    | Adds::Variable
                    | Adds::Instruction
            ) => {}
            None => self.act(act, window, cx),
        }
        match adds {
            Adds::Act(_) => {}
            Adds::Run(command) => self.run(command, window, cx),
            Adds::Link => self.open_link(window, cx),
            Adds::Files => cx.emit(RichTextEvent::Wants(Wants::Files)),
            Adds::FilesOfPage => cx.emit(RichTextEvent::Wants(Wants::FilesOfPage)),
            Adds::Templates => self.open_templates(window, cx),
            Adds::Macros => self.open_macros(window, cx),
            // Something to start with. What it is about is asked at once.
            Adds::Variable => {
                let attrs = variable("Variable", &Kind::Line);
                self.add_part(Inline::Macro(Macro::of(&attrs)), window, cx);
            }
            Adds::Instruction => {
                self.add_part(Inline::Placeholder("Say what goes here".into()), window, cx);
            }
            Adds::Synced => {
                let open = self.about.pictures.open.clone();
                window.defer(cx, move |window, cx| open(&Open::Browser(None), window, cx));
            }
            Adds::Mention | Adds::Emoji | Adds::Any => {
                // What is selected stays: the sign comes after it.
                let selection = self.editor.selection();
                if selection.anchor != selection.head {
                    let right = Command::Move {
                        to: Step::Letter { forward: true },
                        select: false,
                    };
                    self.run(&right, window, cx);
                }
                let before = self
                    .editor
                    .step(self.editor.selection().head, By::Letter, false);
                let text = self
                    .text(before.text)
                    .map(|it| it.line.text[before.at..].chars().next());
                let is_letter = matches!(text, Some(Some(letter)) if !letter.is_whitespace())
                    && before != self.editor.selection().head;
                let sign = if matches!(adds, Adds::Emoji) {
                    self.asked_emoji = Some(Spot {
                        at: self.editor.selection().head.at + usize::from(is_letter),
                        ..self.editor.selection().head
                    });
                    ":"
                } else if matches!(adds, Adds::Any) {
                    // Where a list was closed before, too.
                    self.dismissed = None;
                    "/"
                } else {
                    "@"
                };
                let space = if is_letter { " " } else { "" };
                self.act(Act::Type(format!("{space}{sign}")), window, cx);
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
        let is_grouped = self.is_on_page()
            && self
                .editor
                .typed_before('/')
                .is_some_and(|it| it.1.trim().is_empty());
        let group = |index: usize| match suggest.choices.get(index) {
            Some(Choice::Insert(it)) if is_grouped => Some(group_of(it).2),
            _ => None,
        };
        let heading = |index: usize| {
            let above = index.checked_sub(1).and_then(group);
            group(index).filter(|it| above != Some(*it))
        };
        let rows = suggest.choices.iter().enumerate().map(|(index, choice)| {
            let is_chosen = index == suggest.chosen;
            let (sign, name, hint) = match choice {
                Choice::Insert(it) => {
                    let icon = Icon::new(it.icon).size_4();
                    let icon = icon.text_color(roles.text_muted);
                    (
                        icon.into_any_element(),
                        SharedString::from(it.name),
                        SharedString::from(it.hint),
                    )
                }
                Choice::Template(it) => {
                    let icon = Icon::new(IconName::LayoutGrid).size_4();
                    let icon = icon.text_color(roles.text_muted).into_any_element();
                    (icon, it.name.clone().into(), "Template".into())
                }
                Choice::Macro(it) => {
                    let icon = Icon::new(IconName::Puzzle).size_4();
                    let icon = icon.text_color(roles.text_muted).into_any_element();
                    (icon, it.about.name.into(), it.does.into())
                }
                Choice::Day(name, day) => {
                    let icon = Icon::new(IconName::Calendar).size_4();
                    let icon = icon.text_color(roles.text_muted).into_any_element();
                    (icon, (*name).into(), day_text(*day).into())
                }
                Choice::Emoji(it) => {
                    let name = it.shortcode().unwrap_or(it.name());
                    let sign = div().child(it.as_str()).into_any_element();
                    (sign, format!(":{name}:").into(), "".into())
                }
                Choice::Person(it) => {
                    let name = SharedString::from(it.name.clone());
                    // Only when there is someone else with the same name.
                    let mut others = suggest.choices.iter();
                    let is_double = others.any(|other| {
                        matches!(other, Choice::Person(other)
                            if other.name == it.name && other.id != it.id)
                    });
                    let hint = match is_agent(&it.id, cx) {
                        true => Some(AGENT.into()),
                        false => it.email.clone().filter(|_| is_double),
                    };
                    let sign = person(Some(name.clone()), cx).of(Some(it.id.clone()));
                    let sign = sign.into_any_element();
                    (sign, name, hint.unwrap_or_default().into())
                }
            };
            let label: SharedString = match choice {
                Choice::Person(_) | Choice::Template(_) | Choice::Macro(_) if !hint.is_empty() => {
                    format!("{name}, {hint}").into()
                }
                _ => name.clone(),
            };
            let has_two_lines = matches!(choice, Choice::Person(_) | Choice::Macro(_));
            let full = label.clone();
            let row = h_flex()
                .id(("suggestion", index))
                .role(Role::ListBoxOption)
                .aria_label(label)
                .aria_selected(is_chosen)
                .when(is_chosen, |row| {
                    let bar = enter_bar(cx).left(px(2.));
                    row.bg(roles.selected).aria_active_descendant().child(bar)
                })
                .relative()
                .min_h_8()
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
                .child(h_flex().min_w_5().justify_center().child(sign))
                .map(|row| {
                    let small = div().truncate().text_xs().text_color(roles.text_muted);
                    let name = div().truncate().child(name);
                    if !has_two_lines {
                        return row
                            .child(name.flex_1().min_w_0())
                            .child(small.max_w(px(130.)).child(hint));
                    }
                    // An address has the whole width, because it says which of the two it is.
                    let has_hint = !hint.is_empty();
                    let both = v_flex().flex_1().min_w_0().child(name);
                    row.when(has_hint, Styled::py_1)
                        .child(both.when(has_hint, |both| both.child(small.child(hint))))
                })
                .when(full.len() >= LONG_NAME, |row| {
                    row.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                })
                .on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx)))
                .test_support();
            let heading = heading(index).map(|heading| {
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(heading)
            });
            // Together, so that the list scrolls to a row by its number.
            v_flex().flex_shrink_0().children(heading).child(row)
        });
        let rows: Vec<_> = rows.collect();
        let list = v_flex()
            .id("suggestions")
            .role(Role::ListBox)
            .aria_label("Suggestions")
            .max_h(px(312.))
            .p_1()
            .overflow_y_scroll()
            .track_scroll(&suggest.scroll)
            .children(rows)
            .test_support();
        let note = suggest.note.map(|note| {
            div()
                .id("suggestions-note")
                .role(Role::Status)
                .aria_label(note)
                .px_3()
                .py_2()
                .text_xs()
                .text_color(roles.text_muted)
                .child(note)
                .test_support()
        });
        let is_empty = suggest.choices.is_empty();
        // Not `on_hover`: that says nothing about a mouse that lies still while you type.
        let (view, pointed) = (cx.weak_entity(), suggest.pointed.clone());
        let watch = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                pointed.set(bounds.contains(&window.mouse_position()));
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    let is_on = bounds.contains(&event.position);
                    if phase == DispatchPhase::Capture && pointed.replace(is_on) && !is_on {
                        let _ = view.update(cx, |this, cx| this.show_answer(cx));
                    }
                });
            },
        );
        let list = v_flex()
            .occlude()
            .popover_style(cx)
            .w(px(280.))
            .text_sm()
            // The focus stays in the text.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .when(!is_empty, |all| all.child(list))
            .children(note)
            .child(watch.absolute().inset_0());
        let list = anchored()
            .attach(caret, gpui_kit::Anchor::BottomLeft)
            .offset(gpui_kit::point(px(0.), px(4.)))
            .child(list);
        // Also above the dialog that the editor is in.
        Some(deferred(list).with_priority(layer_priority(POPUP_PRIORITY) + 1))
    }
}
