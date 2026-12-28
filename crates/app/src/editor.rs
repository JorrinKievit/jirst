//! The rich text editor on screen. What typing does to the document is up to
//! [`jirst_core::editor`], this draws it and says where the caret is.

pub mod block_menu;
mod blocks;
mod chart_form;
pub(crate) mod clipboard;
mod columns;
mod element;
mod find_bar;
pub mod insert;
mod look;
pub mod macros;
mod media;
pub mod place;
pub mod popup;
mod table;
mod table_menu;
pub mod templates;
#[cfg(test)]
mod tests;
pub mod toolbar;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    env,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Bounds, Context, CursorStyle, DispatchPhase, DragMoveEvent, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, Image, IntoElement,
    KeyBinding, KeyBindingContextPredicate, ListAlignment, ListOffset, ListSizingBehavior,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    Role, ScrollHandle, SharedString, Subscription, Task, UTF16Selection, Window,
    base::TestSupportExt,
    canvas,
    component::{ActiveTheme, input::InputState, scroll::ScrollableElement, v_flex},
    div, list, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf::{self, Align, Width},
    editor::{
        Act, By, Copied, Editor, Holder, Mark, NewBlock, Node, Selection, Snapshot, Spot, TableAct,
        TextKind, TextNode, To, web_address, with_new_pictures, without_sources,
    },
};
use serde_json::Value;

pub use self::insert::Mentionable;
use self::{
    block_menu::PageAct,
    chart_form::{ChartForm, ChartShown},
    columns::MovingBlocks,
    element::{Geometry, Marked, Places},
    find_bar::FindBar,
    insert::{Asked, Suggest},
    macros::Came,
    media::Resizing,
    place::Bring,
    popup::{LinkTo, Popup},
    table::{Landing, Rooms, Sizing},
    table_menu::LinesMenu,
};
use crate::{
    new_files::{self, Added},
    panel::rich_text::{Around, EdgeFn},
    theme::{ActiveRoles, focus_ring},
    ui::READING,
};

pub const CONTEXT: &str = "RichText";
/// How long the caret shows, and how long it doesn't.
const BLINK: Duration = Duration::from_millis(530);
/// The height of a line of text.
const LINE: Pixels = px(14. * READING);
/// Beside and above the text of an editor that grows with it.
const SIDE: Pixels = px(12.);
/// How far that text is from the edge of the editor. Move the editor this much, and the text is
/// where it was without one.
pub const BESIDE: Pixels = px(13.);
/// How much lower the text is than without an editor around it.
pub const ABOVE: Pixels = px(46.);
/// Room below the last line of a page, so that nobody types at the edge of the window.
const BELOW: Pixels = px(160.);
/// Drawn above and below what can be seen, so scrolling has something to show at once.
const AROUND: Pixels = px(300.);

/// What a key or button does.
#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    Move {
        to: Step,
        select: bool,
    },
    SelectAll,
    Back(By),
    Forward(By),
    Enter,
    LineBreak,
    Tab {
        back: bool,
    },
    Escape,
    Save,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    PastePlain,
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Sub,
    Sup,
    Color(Option<&'static str>),
    Background(Option<&'static str>),
    Clear,
    Text,
    Heading(u8),
    Bullets,
    Numbers,
    Tasks,
    Quote,
    Rule,
    Link,
    /// The same on a page. Elsewhere the key is that of the palette.
    LinkOnPage,
    /// Ticks the task that the caret is in.
    Check,
    Table(TableAct),
    InsertTable,
    /// Asks how many rows and columns.
    TableSize,
    /// What can be done with the cell or cells, their rows and columns.
    CellMenu,
    /// Asks for the colour of the selected cells.
    CellColour,
    /// Asks for the width of the selected columns.
    ColumnWidth,
    EqualColumns,
    /// Asks for the width when it is none of those of the page.
    TableWidth(Option<Width>),
    TableAlign(Align),
    MakeChart,
    /// What only the text of a page can do. Elsewhere the key is for what is around it.
    Page(PageAct),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Letter { forward: bool },
    Word { forward: bool },
    Row { down: bool },
    RowEnd { forward: bool },
    Page { down: bool },
    End { forward: bool },
}

#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = rich_text, no_json)]
pub struct Do(pub Command);

/// The shortcuts of Jira's help page, as people read them there. "View changes" belongs to editing
/// together, which Jirst doesn't have. `/`, `:` and `@` are typed.
pub const SHORTCUTS: [(&str, &str, Command); 26] = [
    ("Bold", "secondary-b", Command::Bold),
    ("Italic", "secondary-i", Command::Italic),
    ("Underline", "secondary-u", Command::Underline),
    ("Indent list items", "tab", Command::Tab { back: false }),
    (
        "Outdent list items",
        "shift-tab",
        Command::Tab { back: true },
    ),
    ("Strikethrough", "secondary-shift-s", Command::Strike),
    ("Numbered list", "secondary-shift-7", Command::Numbers),
    ("Bullet list", "secondary-shift-8", Command::Bullets),
    ("Quote", "secondary-shift-9", Command::Quote),
    ("Divider", "secondary-shift--", Command::Rule),
    ("Link", "secondary-shift-k", Command::Link),
    ("Code", "secondary-shift-m", Command::Code),
    ("Clear formatting", "secondary-\\", Command::Clear),
    ("Undo", "secondary-z", Command::Undo),
    ("Redo", "secondary-shift-z", Command::Redo),
    ("Paste plain text", "secondary-shift-v", Command::PastePlain),
    ("Table", "shift-alt-t", Command::InsertTable),
    ("Menu of a cell", "shift-f10", Command::CellMenu),
    (
        "Insert row above",
        "secondary-alt-up",
        Command::Table(TableAct::RowAbove),
    ),
    (
        "Insert row below",
        "secondary-alt-down",
        Command::Table(TableAct::RowBelow),
    ),
    (
        "Insert column left",
        "secondary-alt-left",
        Command::Table(TableAct::ColumnLeft),
    ),
    (
        "Insert column right",
        "secondary-alt-right",
        Command::Table(TableAct::ColumnRight),
    ),
    (
        "Move row up",
        "secondary-alt-shift-up",
        Command::Table(TableAct::RowUp),
    ),
    (
        "Move row down",
        "secondary-alt-shift-down",
        Command::Table(TableAct::RowDown),
    ),
    (
        "Move column left",
        "secondary-alt-shift-left",
        Command::Table(TableAct::ColumnBack),
    ),
    (
        "Move column right",
        "secondary-alt-shift-right",
        Command::Table(TableAct::ColumnOn),
    ),
];

/// The ones that a page has on top, from Confluence's list. Ctrl+Alt+C, N and J, Ctrl+Shift+E
/// and Ctrl+Shift+Enter are shortcuts of the page itself.
pub const PAGE_SHORTCUTS: [(&str, &str, Command); 27] = {
    use Command::{Heading, Page, Table};
    const fn key(command: &'static Command) -> Command {
        Page(PageAct::Key(command))
    }
    [
        ("Normal text", "secondary-alt-0", key(&Command::Text)),
        ("Heading 1", "secondary-alt-1", key(&Heading(1))),
        ("Heading 2", "secondary-alt-2", key(&Heading(2))),
        ("Heading 3", "secondary-alt-3", key(&Heading(3))),
        ("Heading 4", "secondary-alt-4", key(&Heading(4))),
        ("Heading 5", "secondary-alt-5", key(&Heading(5))),
        ("Heading 6", "secondary-alt-6", key(&Heading(6))),
        ("Subscript", "secondary-shift-,", key(&Command::Sub)),
        ("Superscript", "secondary-shift-.", key(&Command::Sup)),
        (
            "Highlight in yellow",
            "secondary-alt-y",
            key(&Command::Background(Some(toolbar::HIGHLIGHT))),
        ),
        (
            "Align left",
            "secondary-shift-l",
            Page(PageAct::Align(Align::Start)),
        ),
        (
            "Align in the middle",
            "secondary-alt-e",
            Page(PageAct::Align(Align::Center)),
        ),
        (
            "Align right",
            "secondary-alt-t",
            Page(PageAct::Align(Align::End)),
        ),
        ("Menu of a block", "secondary-shift-h", Page(PageAct::Menu)),
        (
            "Move block up",
            "ctrl-shift-up",
            Page(PageAct::Move { down: false }),
        ),
        (
            "Move block down",
            "ctrl-shift-down",
            Page(PageAct::Move { down: true }),
        ),
        (
            "Insert a picture, film or file",
            "secondary-m",
            Page(PageAct::Files),
        ),
        ("Insert a macro", "secondary-shift-a", Page(PageAct::Macros)),
        (
            "Insert a table",
            "secondary-shift-i",
            key(&Command::InsertTable),
        ),
        (
            "Insert row above the caret",
            "secondary-alt--",
            key(&Table(TableAct::RowAbove)),
        ),
        (
            "Insert row below the caret",
            "secondary-alt-=",
            key(&Table(TableAct::RowBelow)),
        ),
        (
            "Insert column left of the caret",
            "secondary-alt-[",
            key(&Table(TableAct::ColumnLeft)),
        ),
        (
            "Insert column right of the caret",
            "secondary-alt-]",
            key(&Table(TableAct::ColumnRight)),
        ),
        (
            "Width of the column",
            "secondary-alt-shift-r",
            key(&Command::ColumnWidth),
        ),
        ("Find and replace", "secondary-f", Page(PageAct::Find)),
        (
            "Keyboard shortcuts",
            "secondary-/",
            Page(PageAct::Shortcuts),
        ),
        ("Link", "secondary-k", Command::LinkOnPage),
    ]
};

/// Call it once, when the app starts.
pub fn init(cx: &mut App) {
    let mut all: Vec<(String, Command)> = SHORTCUTS
        .iter()
        .chain(&PAGE_SHORTCUTS)
        .map(|(_, keys, command)| (keys.to_string(), command.clone()))
        .collect();
    all.push(("menu".into(), Command::CellMenu));
    let mac = cfg!(target_os = "macos");
    let forward = true;
    let steps = [
        ("left", Step::Letter { forward: false }),
        ("right", Step::Letter { forward }),
        ("up", Step::Row { down: false }),
        ("down", Step::Row { down: true }),
        ("home", Step::RowEnd { forward: false }),
        ("end", Step::RowEnd { forward }),
        ("pageup", Step::Page { down: false }),
        ("pagedown", Step::Page { down: true }),
    ];
    let more = if mac {
        [
            ("alt-left", Step::Word { forward: false }),
            ("alt-right", Step::Word { forward }),
            ("cmd-up", Step::End { forward: false }),
            ("cmd-down", Step::End { forward }),
        ]
    } else {
        [
            ("ctrl-left", Step::Word { forward: false }),
            ("ctrl-right", Step::Word { forward }),
            ("ctrl-home", Step::End { forward: false }),
            ("ctrl-end", Step::End { forward }),
        ]
    };
    for (keys, to) in steps.into_iter().chain(more) {
        let with_shift = match keys.rsplit_once('-') {
            Some((held, key)) => format!("{held}-shift-{key}"),
            None => format!("shift-{keys}"),
        };
        let to_here = |select| Command::Move { to, select };
        all.push((with_shift, to_here(true)));
        all.push((keys.into(), to_here(false)));
    }
    let word = if mac { "alt" } else { "ctrl" };
    all.extend([
        (format!("{word}-backspace"), Command::Back(By::Word)),
        (format!("{word}-delete"), Command::Forward(By::Word)),
    ]);
    let mut others = vec![
        ("secondary-a", Command::SelectAll),
        ("backspace", Command::Back(By::Letter)),
        ("shift-backspace", Command::Back(By::Letter)),
        ("delete", Command::Forward(By::Letter)),
        ("enter", Command::Enter),
        ("shift-enter", Command::LineBreak),
        ("secondary-enter", Command::Save),
        // As in Jira, which leaves it out of its help page.
        ("secondary-alt-enter", Command::Check),
        ("escape", Command::Escape),
        ("secondary-c", Command::Copy),
        ("secondary-x", Command::Cut),
        ("secondary-v", Command::Paste),
    ];
    if mac {
        others.push(("cmd-backspace", Command::Back(By::Line)));
    } else {
        // As in other Windows programs.
        others.push(("ctrl-y", Command::Redo));
    }
    all.extend(others.into_iter().map(|(keys, it)| (keys.into(), it)));
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    // The mapper finds the key for Ctrl+Shift+7 on every keyboard.
    let all = all.into_iter().filter_map(|(keys, command)| {
        let action = Box::new(Do(command));
        KeyBinding::load(&keys, action, context.clone(), false, None, cx).ok()
    });
    let all: Vec<_> = all.collect();
    cx.bind_keys(all);
}

/// What the editor is for.
#[derive(Clone, Default)]
pub struct About {
    /// For screen readers, such as "Description".
    pub name: SharedString,
    /// Shows when there is nothing in it.
    pub hint: SharedString,
    /// One line without formatting, such as a summary.
    pub plain: bool,
    /// Who can be mentioned. Without it, `@` is only a letter.
    pub people: Option<Mentionable>,
    /// The pictures of the work item, looked up as in the panel.
    pub pictures: Rc<Around>,
    /// This person can't add attachments here, so no files either.
    pub no_files: bool,
    /// The key of the work item that the text is on. Its pictures can't go to another one.
    pub item: Option<String>,
    /// As high as its text, up to half of the window. Otherwise it fills the place it gets.
    pub grows: bool,
    /// A page of Confluence: as wide as in the reading view, without a box around it.
    pub page: bool,
    /// How wide the lines of that page are.
    pub width: adf::Width,
    /// A template of Confluence, which can have variables and instructions.
    pub template: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum RichTextEvent {
    Changed,
    /// Ctrl+Enter.
    Save,
    /// Escape.
    Leave,
    /// Files that were pasted or dropped, where nothing can take them in: see [`new_files`].
    Files(Vec<PathBuf>),
    /// A picture that was pasted, such as a screenshot.
    Picture(Image),
    /// Someone wants to set up this macro.
    SetUp(Spot, Came),
    /// Only on a page.
    Wants(Wants),
}

/// What the screen around the text of a page does for it.
#[derive(Clone, PartialEq, Debug)]
pub enum Wants {
    /// Chooses files on this computer.
    Files,
    /// Chooses one that the page has.
    FilesOfPage,
    /// Opens the settings of the picture or file here.
    Media(Spot),
    ShowMedia(Spot),
    /// Chooses another file for its place.
    Replace(Spot),
    /// Asks where a link goes, and how it shows.
    Link {
        over: Selection,
        /// Of the link that is there.
        url: Option<String>,
    },
    Open(String),
    /// This address was pasted before the caret.
    Pasted(String),
    /// What was copied in another text has pictures or files.
    PasteWithFiles,
    /// Copies a link to this heading, counted from the top, or to the page itself.
    CopyLink {
        heading: Option<usize>,
    },
    /// The buttons went from above the text to the selected words, or back.
    ToolsMoved,
}

/// How much a drag selects at a time: once, double or triple clicked.
#[derive(Clone, Copy, PartialEq)]
enum Grain {
    Letter,
    Word,
    Block,
}

/// What waits until an input method has handed over its text.
enum After {
    Click(MouseDownEvent),
    /// On what a macro shows, with how many clicks.
    Macro(Spot, usize),
    Drop(Vec<PathBuf>, Point<Pixels>),
    Run(Command),
}

struct Drag {
    grain: Grain,
    /// What the first click selected.
    first: (Spot, Spot),
}

/// Up, down, Page Up and Page Down can go to something that isn't drawn yet.
struct Lands {
    /// In the same place on screen, or in the first or last row of the text that the caret is in.
    at: Option<Point<Pixels>>,
    x: Pixels,
    down: bool,
    select: bool,
}

/// A place in the text of the panel, to go on from in the editor. The two draw a text the same.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InBlock {
    index: usize,
    /// From the top left of the block, with the room above it.
    offset: Point<Pixels>,
}

impl InBlock {
    /// `blocks` are where the blocks of the document are, from top to bottom.
    pub fn of(blocks: &[Bounds<Pixels>], at: Point<Pixels>) -> Option<InBlock> {
        let index = blocks.iter().rposition(|block| block.top() <= at.y)?;
        let offset = at - blocks[index].origin;
        Some(InBlock { index, offset })
    }
}

pub struct RichText {
    editor: Editor,
    about: About,
    focus: FocusHandle,
    list: ListState,
    /// The blocks that the list knows about.
    listed: Vec<Node>,
    /// Scrolls along above the text, as the first row of the list.
    above: Option<Rc<EdgeFn>>,
    /// The room at the top of that for what floats there.
    free: Pixels,
    /// How wide the text can be on a page, from the last frame.
    room: Cell<Pixels>,
    /// A block on its way to a place in the window.
    bring: Option<Bring>,
    places: Places,
    /// The caret is at the end of a row that wraps, and not at the start of the next one.
    upstream: bool,
    /// Up and down stay at this x, also over a short line.
    column: Option<Pixels>,
    drag: Option<Drag>,
    /// Someone pulls at the side of a picture.
    resizing: Option<Resizing>,
    /// How wide the picture at an end of the selection could be in the last frame.
    whole_width: Option<(u64, Pixels)>,
    /// The part of each text that is selected, and whether the next one is too.
    selected: HashMap<u64, (Range<usize>, bool)>,
    /// Scroll to the caret in the next frame.
    reveal: bool,
    blink: bool,
    _blinking: Option<Task<()>>,
    suggest: Option<Suggest>,
    /// Where Escape closed the suggestions, so they stay closed there.
    dismissed: Option<Spot>,
    /// What Jira was asked for the mention that is being typed.
    asked: Option<Asked>,
    popup: Option<Popup>,
    /// How high all blocks are together, once they were drawn. Only when it grows with them.
    height: Option<Pixels>,
    /// One line without buttons, until someone goes there.
    is_small: bool,
    popup_focus: FocusHandle,
    /// Of the first button in the popup of a link.
    open_focus: FocusHandle,
    /// Around what each macro shows, by its block.
    drawn_macros: HashMap<u64, (FocusHandle, Subscription)>,
    /// The colon that the emoji button typed.
    asked_emoji: Option<Spot>,
    /// Where the caret was drawn last, for what opens under it.
    last_caret: Option<Bounds<Pixels>>,
    after: Vec<After>,
    /// On Windows the input method goes on after a click. Without waiting for it, its text would
    /// come in twice.
    waits: bool,
    /// The last change was typed. The button of a table cell would be in the way of the letters.
    is_typing: bool,
    /// The form of a macro is open next to the text.
    pub is_set_up: bool,
    folded: HashSet<u64>,
    /// The input, and what it was last set to.
    titles: HashMap<u64, (Entity<InputState>, String, Subscription)>,
    /// Where the caret goes when the next frame has drawn what is there.
    lands: Option<Lands>,
    /// The caret goes here once that block is drawn.
    clicked: Option<InBlock>,
    /// Of the row with buttons, in the last frame. It leaves out the ones that don't fit.
    toolbar_width: Rc<Cell<Option<Pixels>>>,
    /// Tables and code can scroll sideways.
    sideways: HashMap<u64, ScrollHandle>,
    /// The table, rows and columns of the selected cells, when there are several.
    cells: Option<(u64, Range<usize>, Range<usize>)>,
    rooms: Rc<RefCell<Rooms>>,
    /// A width of a table that is being dragged.
    sizing: Option<Sizing>,
    /// Where the rows or columns that are being dragged would go.
    landing: Option<Landing>,
    /// Someone drags blocks of a page, and this is where they would go.
    is_moving: bool,
    drop_to: Option<To>,
    /// The blocks that the selection is in, on a page.
    chosen_blocks: Vec<u64>,
    /// The one that its handle selected, and that selection.
    picked: Option<(Selection, u64)>,
    find_bar: Option<FindBar>,
    /// The buttons are at the selected words, and not above the text.
    is_unpinned: bool,
    /// Escape while something is dragged.
    _drag_keys: Option<Subscription>,
    /// The menu of a row, a column or the table.
    menu: Option<LinesMenu>,
    charts: HashMap<u64, ChartShown>,
    chart_form: Option<ChartForm>,
    /// With `JIRST_TIMING=1`, when the last change came in. It prints how long the frame took.
    since: Option<Instant>,
    _focus: [Subscription; 2],
}

impl EventEmitter<RichTextEvent> for RichText {}

impl Focusable for RichText {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RichText {
    pub fn new(
        document: Option<&Value>,
        about: About,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RichText {
        let editor = if about.plain {
            let text = document.map(|it| match it {
                Value::String(text) => text.clone(),
                document => adf::plain(document),
            });
            Editor::plain(&text.unwrap_or_default())
        } else {
            Editor::new(document)
        };
        let focus = cx.focus_handle().tab_stop(true);
        let subscriptions = [
            cx.on_focus(&focus, window, |this, window, cx| {
                this.start_blink(window, cx);
            }),
            cx.on_blur(&focus, window, |this, window, cx| {
                // On to the next field, while the address of a link is shown.
                if !this.popup_focus.contains_focused(window, cx) {
                    this.popup = None;
                }
                this._blinking = None;
                this.close_suggestions();
                this.editor.stop_composing();
                cx.notify();
            }),
        ];
        let listed = editor.nodes().to_vec();
        let is_unpinned = about.page && !about.plain && toolbar::is_unpinned(cx);
        RichText {
            list: ListState::new(listed.len(), ListAlignment::Top, AROUND),
            editor,
            about,
            focus,
            listed,
            above: None,
            free: px(0.),
            room: Cell::default(),
            bring: None,
            places: Rc::new(RefCell::new(Geometry::default())),
            upstream: false,
            column: None,
            drag: None,
            resizing: None,
            whole_width: None,
            selected: HashMap::new(),
            reveal: false,
            blink: true,
            _blinking: None,
            suggest: None,
            dismissed: None,
            asked: None,
            popup: None,
            height: None,
            is_small: false,
            popup_focus: cx.focus_handle(),
            open_focus: cx.focus_handle().tab_stop(true),
            drawn_macros: HashMap::new(),
            asked_emoji: None,
            last_caret: None,
            after: Vec::new(),
            waits: cfg!(windows),
            is_typing: false,
            is_set_up: false,
            folded: HashSet::new(),
            titles: HashMap::new(),
            lands: None,
            clicked: None,
            toolbar_width: Rc::default(),
            sideways: HashMap::new(),
            cells: None,
            rooms: Rc::default(),
            sizing: None,
            landing: None,
            is_moving: false,
            drop_to: None,
            chosen_blocks: Vec::new(),
            picked: None,
            find_bar: None,
            is_unpinned,
            _drag_keys: None,
            menu: None,
            charts: HashMap::new(),
            chart_form: None,
            since: None,
            _focus: subscriptions,
        }
    }

    /// `None` when there is nothing in it.
    pub fn document(&self) -> Option<Value> {
        self.editor.document()
    }

    /// The text of an editor for one line, as someone typed it.
    pub fn line(&self) -> &str {
        match self.editor.nodes() {
            [Node::Text(it), ..] => &it.line.text,
            _ => "",
        }
    }

    pub fn changed(&self) -> bool {
        self.editor.changed()
    }

    /// Whether nobody wrote anything. Quick enough for every frame.
    pub fn is_empty(&self) -> bool {
        self.editor.is_empty()
    }

    pub fn set_people(&mut self, people: Mentionable) {
        self.about.people = Some(people);
    }

    /// What a screen reader calls it.
    pub fn set_name(&mut self, name: &'static str) {
        self.about.name = name.into();
    }

    pub fn set_small(&mut self, is_small: bool, cx: &mut Context<Self>) {
        self.is_small = is_small;
        cx.notify();
    }

    /// Goes on where the text ends, with the keyboard.
    pub fn go_on_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if let Some(end) = self.end(true) {
            self.select(end, end, false, window, cx);
        }
    }

    /// Goes on at this place, with the keyboard.
    pub fn go_on_at(&mut self, at: InBlock, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let mut leaves = Vec::new();
        add_leaves(
            self.listed.get(at.index).map_or(&[], std::slice::from_ref),
            &mut leaves,
        );
        if let Some(first) = leaves.first() {
            let start = Spot {
                text: first.key(),
                at: 0,
            };
            self.select(start, start, false, window, cx);
            self.clicked = Some(at);
        }
    }

    /// Whether the keyboard is in a menu or popup of the editor, or somewhere else.
    pub fn is_elsewhere(&self, window: &Window) -> bool {
        self.popup.is_some()
            || self.menu.is_some()
            || self.suggest.is_some()
            || !self.focus.is_focused(window)
    }

    /// Starts again with nothing in it.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.show(None, cx);
    }

    /// Starts again with this in it.
    pub fn show(&mut self, document: Option<&Value>, cx: &mut Context<Self>) {
        self.editor = if self.about.plain {
            Editor::plain("")
        } else {
            Editor::new(document)
        };
        self.close_suggestions();
        self.dismissed = None;
        self.popup = None;
        self.chart_form = None;
        self.follow(cx);
    }

    /// The text as it is now. Another thread can write it down.
    pub fn snapshot(&self) -> Snapshot {
        self.editor.snapshot()
    }

    /// How many steps back there are.
    pub fn steps(&self) -> usize {
        self.editor.steps()
    }

    pub fn has_comment(&self, id: &str) -> bool {
        self.editor.has_comment(id)
    }

    /// The comments that lost their words since the last time this was asked.
    pub fn take_lost(&mut self) -> Vec<String> {
        self.editor.take_lost().map_or(Vec::new(), |it| it.0)
    }

    /// Whether another version of the text would be in the way of what someone is doing.
    pub fn is_busy(&self) -> bool {
        self.editor.composing().is_some()
            || !self.after.is_empty()
            || self.popup.is_some()
            || self.suggest.is_some()
            || self.drag.is_some()
            || self.is_set_up
            || self.sizing.is_some()
            || self.landing.is_some()
            || self.is_moving
            || self.menu.is_some()
            || self.chart_form.is_some()
            || self.resizing.is_some()
    }

    /// Goes on with another version of the text. The caret stays on its words, and what is in view
    /// stays where it is. Nobody hears `Changed`.
    pub fn take(&mut self, document: &Value, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        let first = self.row(0);
        let block = top.item_ix.checked_sub(first);
        let block = block.and_then(|at| self.listed.get(at)).map(Node::key);
        match document {
            Value::String(text) if self.about.plain => self.editor = Editor::plain(text),
            document => self.editor.go_on_with(document),
        }
        self.clicked = None;
        self.lands = None;
        self.draw_again(cx);
        // Nobody typed, so the caret can stay out of sight.
        self.reveal = false;
        let now = block.and_then(|key| self.listed.iter().position(|it| it.key() == key));
        if let Some(now) = now {
            self.list.scroll_to(ListOffset {
                item_ix: now + first,
                ..top
            });
        }
    }

    // Changing the document.

    /// Everything that changes the document goes through here.
    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.is_typing = matches!(
            act,
            Act::Type(_) | Act::Compose { .. } | Act::Back(_) | Act::Forward(_)
        );
        self.change(window, cx, |editor| editor.act(act, Instant::now()));
    }

    /// The document, to look at.
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Changes something that only pages have, and gives what the document said.
    pub fn change_page<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Editor) -> T,
    ) -> T {
        self.is_typing = false;
        let mut said = None;
        self.change(window, cx, |editor| said = Some(change(editor)));
        said.expect("a change is done at once")
    }

    /// `[Title]` becomes a link from now on.
    pub fn link_pages(&mut self, address: jirst_core::editor::PageAddress) {
        self.editor.link_pages(address);
    }

    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Editor),
    ) {
        self.since = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        change(&mut self.editor);
        self.clicked = None;
        // It belongs to a place in the text that can be somewhere else now.
        self.popup = None;
        self.follow(cx);
        self.find_suggestions(cx);
        self.start_blink(window, cx);
        window.invalidate_character_coordinates();
    }

    /// Brings everything on screen in line with the document.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if self.draw_again(cx) {
            cx.emit(RichTextEvent::Changed);
        }
    }

    /// The same without telling anyone. Whether something is different.
    fn draw_again(&mut self, cx: &mut Context<Self>) -> bool {
        self.upstream = false;
        self.column = None;
        self.reveal = true;
        self.unfold_caret();
        let new = self.editor.nodes();
        let old = &self.listed;
        let same = |(a, b): &(&Node, &Node)| a.is(b);
        let before = old.iter().zip(new).take_while(same).count();
        let most = old.len().min(new.len()) - before;
        let ends = old.iter().rev().zip(new.iter().rev());
        let after = ends.take(most).take_while(same).count();
        let (was, is) = (before..old.len() - after, before..new.len() - after);
        cx.notify();
        if was.is_empty() && is.is_empty() {
            return false;
        }
        let rows = |blocks: Range<usize>| self.row(blocks.start)..self.row(blocks.end);
        let (was, is) = (rows(was), rows(is));
        if was.len() == is.len() {
            self.list.remeasure_items(was);
        } else {
            // The list goes to the top of a block that changed, but the text shouldn't move.
            let top = self.list.logical_scroll_top();
            let stays = was.contains(&top.item_ix) && is.contains(&top.item_ix);
            self.list.splice(was, is.len());
            if stays {
                self.list.scroll_to(ListOffset { ..top });
            }
        }
        self.listed = new.to_vec();
        self.charts_changed();
        self.find_again();
        true
    }

    /// The row of a block in the list.
    fn row(&self, block: usize) -> usize {
        block + usize::from(self.above.is_some())
    }

    pub fn run(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggest.is_some() && self.run_in_suggestions(command, window, cx) {
            return;
        }
        if self.finish_composing(After::Run(command.clone()), window, cx) {
            return;
        }
        let act = match command {
            Command::Move { to, select } => return self.step(*to, *select, window, cx),
            Command::SelectAll => {
                let (Some(first), Some(last)) = (self.end(false), self.end(true)) else {
                    return;
                };
                self.select(first, last, false, window, cx);
                self.reveal = false;
                return;
            }
            // To what is there about the place of the caret.
            Command::Tab { back: false }
                if matches!(self.popup, Some(Popup::Macro { .. } | Popup::Shows { .. })) =>
            {
                return self.open_focus.focus(window, cx);
            }
            Command::Tab { back } => return self.tab(*back, window, cx),
            Command::Escape if self.sizing.is_some() => return self.stop_sizing(cx),
            Command::Escape if self.resizing.take().is_some() => return cx.notify(),
            Command::Escape if self.popup.is_some() => return self.close_popup(window, cx),
            Command::Escape if self.find_bar.is_some() => return self.close_find(window, cx),
            Command::Escape => return cx.emit(RichTextEvent::Leave),
            Command::Save => return cx.emit(RichTextEvent::Save),
            Command::Undo => return self.change(window, cx, |editor| _ = editor.undo()),
            Command::Redo => return self.change(window, cx, |editor| _ = editor.redo()),
            Command::Copy => return self.copy(cx),
            Command::Cut => {
                let Selection { anchor, head } = self.editor.selection();
                if anchor == head {
                    return;
                }
                self.copy(cx);
                if self.picked_block().is_some() {
                    return self.run_on_page(PageAct::Delete, window, cx);
                }
                Act::Back(By::Letter)
            }
            Command::Paste => return self.paste(window, cx),
            Command::PastePlain => match cx.read_from_clipboard().and_then(|it| it.text()) {
                Some(text) => Act::PastePlain(text),
                None => return,
            },
            Command::Link => return self.open_link(window, cx),
            Command::LinkOnPage if self.is_on_page() => return self.open_link(window, cx),
            Command::LinkOnPage => return cx.propagate(),
            Command::Enter if self.about.plain => return cx.emit(RichTextEvent::Save),
            Command::Enter if self.selected_chart().is_some() => {
                return self.open_chart_options(self.selected_chart(), window, cx);
            }
            Command::Enter if self.open_whole(window, cx) => {
                self.open_focus.focus(window, cx);
                return;
            }
            // Not over it, because Enter opens it in other places.
            Command::Enter if self.synced_block().is_some() => return,
            Command::Enter => match self.selected_atom() {
                Some(at) => {
                    self.press_atom(at, window, cx);
                    if let Some(Popup::Link { .. } | Popup::Media { .. }) = self.popup {
                        self.open_focus.focus(window, cx);
                    }
                    return;
                }
                None => Act::Enter,
            },
            Command::Check => match self.around().last() {
                Some(Node::Text(it)) if matches!(it.kind, TextKind::Task { .. }) => {
                    Act::Check(it.key)
                }
                _ => return,
            },
            Command::LineBreak => Act::LineBreak,
            Command::Back(by) => Act::Back(*by),
            Command::Forward(by) => Act::Forward(*by),
            Command::Bold => Act::Mark(Mark::Bold),
            Command::Italic => Act::Mark(Mark::Italic),
            Command::Underline => Act::Mark(Mark::Underline),
            Command::Strike => Act::Mark(Mark::Strike),
            Command::Code => Act::Mark(Mark::Code),
            Command::Sub => Act::Mark(Mark::Sub),
            Command::Sup => Act::Mark(Mark::Sup),
            Command::Color(color) => Act::Mark(Mark::Colour(color.map(Into::into))),
            Command::Background(color) => Act::Mark(Mark::Background(color.map(Into::into))),
            Command::Clear => Act::ClearFormatting,
            Command::Text => Act::Kind(TextKind::Paragraph),
            Command::Heading(level) => Act::Kind(TextKind::Heading(*level)),
            Command::Bullets => Act::Wrap(Some(Holder::Bullets)),
            Command::Numbers => Act::Wrap(Some(Holder::Numbers { first: 1 })),
            Command::Tasks => Act::Wrap(Some(Holder::Tasks)),
            Command::Quote => Act::Wrap(Some(Holder::Quote)),
            Command::Rule => Act::InsertBlock(NewBlock::Rule),
            Command::Table(act) => return self.table_act(*act, window, cx),
            Command::InsertTable | Command::TableSize
                if self.is_in_table() && !self.can_have_table() =>
            {
                return self.say_no_table_here(window, cx);
            }
            Command::InsertTable => Act::InsertBlock(NewBlock::Table {
                rows: 3,
                columns: 3,
            }),
            Command::TableSize => return self.open_table_size(window, cx),
            // The same key for the block, where there is no cell.
            Command::CellMenu if self.is_on_page() && !self.is_in_table() => {
                return self.run_on_page(PageAct::Menu, window, cx);
            }
            Command::CellMenu => return self.open_cell_menu(window, cx),
            Command::CellColour => return self.open_cell_colours(window, cx),
            Command::ColumnWidth => return self.ask_column_width(window, cx),
            Command::EqualColumns => return self.equal_columns(window, cx),
            Command::TableWidth(to) => return self.widen_table(*to, window, cx),
            Command::TableAlign(to) => return self.align_table(*to, window, cx),
            Command::MakeChart => return self.make_chart(window, cx),
            Command::Page(act) => return self.run_on_page(*act, window, cx),
        };
        self.act(act, window, cx);
    }

    /// Runs what a button or menu says, and goes on typing after it.
    fn press(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.close_suggestions();
        self.run(command, window, cx);
    }

    /// Has the input method hand over its text before something else happens. Says whether that
    /// has to wait.
    fn finish_composing(
        &mut self,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.after.is_empty() {
            self.after.push(after);
            return true;
        }
        if !self.waits || self.editor.composing().is_none() {
            return false;
        }
        // `accepts_text_input` says no for one frame. GPUI then ends the composition, and the
        // text comes in through `replace_text_in_range`.
        self.after.push(after);
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |this, window, cx| this.go_on(window, cx));
            cx.notify();
        });
        cx.notify();
        true
    }

    /// As on Windows.
    #[cfg(test)]
    pub fn waits_for_input_method(&mut self) {
        self.waits = true;
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.after.is_empty() {
            return;
        }
        self.editor.stop_composing();
        for after in std::mem::take(&mut self.after) {
            match after {
                After::Click(event) => {
                    self.mouse_down(&event, window, cx);
                    // The button can be up again by now.
                    self.drag = None;
                }
                After::Macro(at, clicks) => self.press_macro(at, clicks, window, cx),
                After::Drop(files, at) => self.drop_at(files, at, window, cx),
                After::Run(command) => self.run(&command, window, cx),
            }
        }
    }

    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let around = self.around();
        let in_table = around.iter().any(|node| is_table(node));
        let inner = around.iter().rev().find_map(|node| match node {
            Node::Holder(it) => match it.kind {
                Holder::Item | Holder::Tasks => Some(false),
                Holder::Cell { .. } => Some(true),
                _ => None,
            },
            _ => None,
        });
        let is_code = matches!(around.last(), Some(Node::Text(it)) if it.is_code());
        match inner {
            _ if is_code => {}
            Some(true) => return self.next_cell(back, window, cx),
            Some(false) => {}
            None if self.tab_indents(back)
                && self.change_page(window, cx, |it| it.indent(!back)).is_ok() =>
            {
                return;
            }
            // To the next field. Otherwise nobody could leave with the keyboard.
            None if self.drawn_macros.is_empty() => return cx.propagate(),
            None => return self.leave_text(back, window, cx),
        }
        let before = self.editor.nodes().to_vec();
        let act = if back { Act::Outdent } else { Act::Indent };
        self.act(act, window, cx);
        // The first item can't go deeper, and has to let you out of its cell.
        let same = |(a, b): (&Node, &Node)| a.is(b);
        if in_table && before.iter().zip(self.editor.nodes()).all(same) {
            self.next_cell(back, window, cx);
        }
    }

    /// To the next field, past what the macros in the text show: that is only to look at here.
    fn leave_text(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // It ends at the first thing outside of them. The limit is for when there is none.
        for _ in 0..10_000 {
            match back {
                true => window.focus_prev(cx),
                false => window.focus_next(cx),
            }
            if !self.is_in_macro(window, cx) {
                return;
            }
        }
    }

    /// Whether the keyboard is on something that a macro shows.
    pub fn is_in_macro(&self, window: &Window, cx: &App) -> bool {
        let mut macros = self.drawn_macros.values();
        macros.any(|it| it.0.contains_focused(window, cx))
    }

    /// Around what a macro shows. The keyboard doesn't stay in there.
    fn guard_macro(
        &mut self,
        key: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let guard = self.drawn_macros.entry(key).or_insert_with(|| {
            let guard = cx.focus_handle();
            let coming = cx.on_focus_in(&guard, window, |this, window, cx| {
                // Tab goes on in its own direction: back to the text would go round and round.
                match window.last_input_was_keyboard() {
                    true => this.leave_text(window.modifiers().shift, window, cx),
                    false => this.focus.focus(window, cx),
                }
            });
            (guard, coming)
        });
        guard.0.clone()
    }

    // The clipboard.

    fn copy(&self, cx: &mut Context<Self>) {
        let Selection { anchor, head } = self.editor.selection();
        if anchor == head {
            return;
        }
        self.put_on_clipboard(self.copied(), cx);
    }

    fn put_on_clipboard(&self, copied: Copied, cx: &mut Context<Self>) {
        clipboard::write(&copied.plain, &copied.html, cx);
        cx.set_global(clipboard::LastCopied {
            editor: cx.entity_id(),
            item: self.about.item.clone(),
            // A page has its files itself, and not Jira.
            attachments: match self.is_on_page() {
                true => HashMap::new(),
                false => self.attachments_in(copied.nodes.clone()),
            },
            copied,
        });
    }

    /// The attachments of the pictures in here that Jira has, by the id that they have in a text.
    fn attachments_in(&self, nodes: Vec<Node>) -> HashMap<String, String> {
        let mut all = HashMap::new();
        with_new_pictures(nodes, &mut |id, _| {
            all.extend((self.about.pictures.attachment)(id).map(|it| (id.into(), it)));
            None
        });
        all
    }

    /// Puts files where the caret is, as pictures when they are.
    fn take_in(&mut self, event: RichTextEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.about.template {
            let why = "Confluence can't have pictures or files in a template";
            return new_files::say(vec![why.into()], window, cx);
        }
        if !new_files::is_on(cx) || self.is_on_page() {
            return cx.emit(event);
        }
        if self.about.no_files {
            return new_files::say(vec![new_files::NOT_ALLOWED.into()], window, cx);
        }
        let (files, mut problems) = new_files::read_all(&event, cx);
        for Added { id, name, size } in new_files::add(files, &mut problems, cx) {
            let block = match size {
                Some((width, height)) => NewBlock::Picture {
                    media: id,
                    name,
                    width,
                    height,
                },
                None => NewBlock::File { media: id, name },
            };
            self.act(Act::InsertBlock(block), window, cx);
        }
        new_files::say(problems, window, cx);
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.about.plain
            && let Some(files) = clipboard::files(cx)
        {
            return self.take_in(files, window, cx);
        }
        let (plain, html) = clipboard::read(cx);
        if plain.is_empty() && html.is_none() {
            return;
        }
        let address = Some(plain.trim().to_string()).filter(|it| !it.contains(char::is_whitespace));
        let own = cx.try_global::<clipboard::LastCopied>();
        let own = own.filter(|own| clipboard::same_text(&own.copied.plain, &plain));
        let nodes = match own {
            // Their files have to come along, and that can take a while.
            Some(own)
                if self.is_on_page()
                    && (own.item.is_none() || own.item != self.about.item)
                    && has_files(&own.copied.nodes) =>
            {
                return cx.emit(RichTextEvent::Wants(Wants::PasteWithFiles));
            }
            Some(own) => {
                let nodes = own.copied.nodes.clone();
                let is_here = own.editor == cx.entity_id()
                    || own.item.is_some() && own.item == self.about.item;
                match is_here {
                    true if own.editor == cx.entity_id() => nodes,
                    true => without_sources(nodes),
                    false => {
                        let all = own.attachments.clone();
                        let no_files = self.about.no_files;
                        with_new_pictures(nodes, &mut |id, name| match no_files {
                            true => None,
                            false => new_files::bring(id, name, all.get(id), cx),
                        })
                    }
                }
            }
            None => jirst_core::editor::read_paste(&plain, html.as_deref()),
        };
        self.act(Act::Paste(nodes), window, cx);
        let is_shown = address.is_some_and(|it| self.pasted_address(&it, window, cx));
        // One step later, so that one step back gives the address as it was.
        if self.is_on_page()
            && !is_shown
            && let Some(url) = web_address(&plain).filter(|url| *url == plain.trim())
        {
            cx.emit(RichTextEvent::Wants(Wants::Pasted(url)));
        }
    }

    /// The text of a page, and not its title. A template looks like one, and has no files or page
    /// of its own.
    fn is_on_page(&self) -> bool {
        self.about.page && !self.about.plain && !self.about.template
    }

    // The caret.

    fn end(&self, last: bool) -> Option<Spot> {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        let node = if last { leaves.last() } else { leaves.first() }?;
        Some(Spot {
            text: node.key(),
            at: if last { length(node) } else { 0 },
        })
    }

    fn select(
        &mut self,
        anchor: Spot,
        head: Spot,
        upstream: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picked = None;
        self.editor.select(Selection { anchor, head });
        self.clicked = None;
        self.upstream = upstream;
        self.close_suggestions();
        self.dismissed = None;
        self.is_typing = false;
        // The other ones have the focus, so the caret doesn't move under them.
        if matches!(
            self.popup,
            Some(
                Popup::Link { .. }
                    | Popup::Media { .. }
                    | Popup::Macro { .. }
                    | Popup::Shows { .. }
            )
        ) {
            self.popup = None;
        }
        self.reveal = true;
        self.unfold_caret();
        self.start_blink(window, cx);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn step(&mut self, to: Step, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Selection { anchor, head } = self.editor.selection();
        let mut column = None;
        let mut lands = None;
        let mut upstream = false;
        let to = match to {
            // The arrows first go to the side of what is selected.
            Step::Letter { forward } if !select && anchor != head => {
                let (first, last) = self.in_order(anchor, head);
                if forward { last } else { first }
            }
            Step::Letter { forward } => self.editor.step(head, By::Letter, forward),
            Step::Word { forward } => self.editor.step(head, By::Word, forward),
            Step::End { forward } => match self.end(forward) {
                Some(end) => end,
                None => return,
            },
            Step::RowEnd { forward } => {
                let places = self.places.borrow();
                match places.leaves.get(&head.text) {
                    Some(leaf) => {
                        let (start, end, wraps) = leaf.row_ends(head.at, self.upstream);
                        upstream = forward && wraps;
                        Spot {
                            at: if forward { end } else { start },
                            ..head
                        }
                    }
                    None => self.editor.step(head, By::Line, forward),
                }
            }
            // All of it shows.
            Step::Page { down } if self.about.plain => match self.end(down) {
                Some(end) => end,
                None => return,
            },
            Step::Page { down } => {
                let view = self.list.viewport_bounds();
                // Out of sight after scrolling: go on from what is in sight.
                let caret = self.caret_bounds(head, self.upstream);
                let caret = caret.unwrap_or(Bounds::centered_at(view.center(), size(px(0.), LINE)));
                let page = view.size.height - LINE;
                self.list.scroll_by(if down { page } else { -page });
                let x = self.column.unwrap_or(caret.left());
                let y = caret.center().y.clamp(view.top(), view.bottom());
                self.lands = Some(Lands {
                    at: Some(point(x, y)),
                    x,
                    down,
                    select,
                });
                return cx.notify();
            }
            Step::Row { down } => {
                let caret = self.caret_bounds(head, self.upstream);
                let x = self.column.or(caret.map(|caret| caret.left()));
                column = x;
                let next = x.and_then(|x| {
                    let places = self.places.borrow();
                    places.next_row(head, self.upstream, x, down)
                });
                match next {
                    Some((spot, at_end)) => {
                        upstream = at_end;
                        spot
                    }
                    None => match self.beyond(head, down) {
                        Some(spot) => {
                            // The right column is only known when that row is there.
                            lands = x.filter(|_| spot.text != head.text).map(|x| Lands {
                                at: None,
                                x,
                                down,
                                select,
                            });
                            spot
                        }
                        None if select => return,
                        // Out of a table or panel at the end of the text.
                        None => return self.act(Act::Leave { below: down }, window, cx),
                    },
                }
            }
        };
        self.select(if select { anchor } else { to }, to, upstream, window, cx);
        self.column = column;
        self.lands = lands;
    }

    /// Ends a step that had to wait for this frame.
    fn land(&mut self, grew: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Someone who types or moves meanwhile has gone on. Until the box has its height, the
        // letter can be below what is drawn.
        if let Some(clicked) = self.clicked
            && !grew
            && let Some(block) = self.list.bounds_for_item(self.row(clicked.index))
        {
            self.clicked = None;
            // The list leaves out the room above its first block.
            let at = block.origin + clicked.offset + point(px(0.), SIDE);
            let nearest = self.places.borrow().nearest(at);
            if let Some((spot, upstream)) = nearest {
                self.select(spot, spot, upstream, window, cx);
            }
        }
        let Some(Lands {
            at,
            x,
            down,
            select,
        }) = self.lands.take()
        else {
            return;
        };
        let Selection { anchor, head } = self.editor.selection();
        let view = self.list.viewport_bounds();
        let is_at_end = if down {
            let last = self.list.bounds_for_item(self.row(self.listed.len() - 1));
            last.is_some_and(|last| last.bottom() <= view.bottom())
        } else {
            let top = self.list.logical_scroll_top();
            top.item_ix == 0 && top.offset_in_item <= px(0.)
        };
        let to = match at {
            // There is no page left, so to the first or last row.
            Some(_) if is_at_end => point(x, if down { view.bottom() } else { view.top() }),
            Some(at) => at,
            None => {
                let places = self.places.borrow();
                let Some(leaf) = places.leaves.get(&head.text) else {
                    return;
                };
                let (top, bottom) = (leaf.bounds.top(), leaf.bounds.bottom());
                point(x, if down { top + px(1.) } else { bottom - px(1.) })
            }
        };
        let Some((spot, upstream)) = self.places.borrow().nearest(to) else {
            return;
        };
        let anchor = if select { anchor } else { spot };
        self.select(anchor, spot, upstream, window, cx);
        self.column = Some(x);
    }

    /// Where up and down go when nothing was drawn there. `None` when the text ends in something
    /// that you can't type after.
    fn beyond(&self, head: Spot, down: bool) -> Option<Spot> {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        let at = leaves.iter().position(|node| node.key() == head.text)?;
        let next = if down {
            leaves.get(at + 1)
        } else {
            at.checked_sub(1).map(|at| &leaves[at])
        };
        if let Some(next) = next {
            let at = if down { 0 } else { length(next) };
            // Out of sight, or beside this one in the last row of a table.
            let is_hidden = !self.places.borrow().leaves.contains_key(&next.key());
            if is_hidden {
                return Some(Spot {
                    text: next.key(),
                    at,
                });
            }
        }
        let around = self.around();
        let here = around.last()?;
        let closed = around.iter().any(|node| match node {
            Node::Text(it) => it.is_code(),
            Node::Holder(it) => matches!(
                it.kind,
                Holder::Table
                    | Holder::Panel(_)
                    | Holder::Expand { .. }
                    | Holder::Quote
                    | Holder::Layout
                    | Holder::Macro(_)
            ),
            Node::Whole(_) => true,
        });
        (!closed).then(|| Spot {
            at: if down { length(here) } else { 0 },
            ..head
        })
    }

    /// Two places in the order of the document.
    fn in_order(&self, a: Spot, b: Spot) -> (Spot, Spot) {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        let place = |spot: Spot| {
            let leaf = leaves.iter().position(|node| node.key() == spot.text);
            (leaf, spot.at)
        };
        if place(a) <= place(b) { (a, b) } else { (b, a) }
    }

    /// Everything the caret is in, from the outside in. The last one is the text itself.
    fn around(&self) -> Vec<&Node> {
        fn find<'a>(nodes: &'a [Node], key: u64, path: &mut Vec<&'a Node>) -> bool {
            for node in nodes {
                path.push(node);
                if node.key() == key || find(node.children(), key, path) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        find(
            self.editor.nodes(),
            self.editor.selection().head.text,
            &mut path,
        );
        path
    }

    fn text(&self, key: u64) -> Option<&TextNode> {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        leaves.into_iter().find_map(|node| match node {
            Node::Text(it) if it.key == key => Some(&**it),
            _ => None,
        })
    }

    fn unfold_caret(&mut self) {
        if self.folded.is_empty() {
            return;
        }
        let around: Vec<u64> = self.around().iter().map(|node| node.key()).collect();
        self.folded.retain(|key| !around.contains(key));
    }

    /// Where the caret was drawn in the last frame.
    fn caret_bounds(&self, spot: Spot, upstream: bool) -> Option<Bounds<Pixels>> {
        let places = self.places.borrow();
        Some(places.leaves.get(&spot.text)?.caret(spot.at, upstream))
    }

    #[cfg(test)]
    pub fn caret(&self) -> Option<Bounds<Pixels>> {
        self.caret_bounds(self.editor.selection().head, self.upstream)
    }

    #[cfg(test)]
    pub fn sees_caret(&self) -> bool {
        let caret = self.caret_bounds(self.editor.selection().head, self.upstream);
        let view = self.list.viewport_bounds();
        caret.is_some_and(|it| it.top() >= view.top() && it.bottom() <= view.bottom())
    }

    fn start_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.blink = true;
        let blinking = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let changed = this.update(cx, |this, cx| {
                    this.blink = !this.blink;
                    cx.notify();
                });
                if changed.is_err() {
                    break;
                }
            }
        });
        // Somebody who wants less motion gets a caret that stays.
        let still = cx.reduce_motion();
        self._blinking = (!still && self.focus.is_focused(window)).then_some(blinking);
    }

    // The mouse.

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        // Or the text would get the focus back from what opens at a date or status.
        window.prevent_default();
        self.popup = None;
        if self.finish_composing(After::Click(event.clone()), window, cx) {
            return;
        }
        let nearest = self.places.borrow().nearest(event.position);
        let Some((spot, upstream)) = nearest else {
            return;
        };
        let atom = {
            let places = self.places.borrow();
            let leaf = places.leaves.get(&spot.text);
            leaf.and_then(|leaf| leaf.atom_at(event.position))
        };
        if let Some(at) = atom
            && event.click_count == 1
            && !event.modifiers.shift
        {
            return self.press_atom(Spot { at, ..spot }, window, cx);
        }
        let is_whole = matches!(self.leaf(spot.text), Some(Node::Whole(_)));
        let grain = match event.click_count {
            _ if is_whole => Grain::Block,
            1 => Grain::Letter,
            2 => Grain::Word,
            _ => Grain::Block,
        };
        if event.modifiers.shift {
            let anchor = self.editor.selection().anchor;
            self.drag = Some(Drag {
                grain: Grain::Letter,
                first: (anchor, anchor),
            });
            return self.select(anchor, spot, upstream, window, cx);
        }
        let first = self.grain_at(spot, grain);
        self.drag = Some(Drag { grain, first });
        self.select(first.0, first.1, upstream, window, cx);
        self.column = None;
    }

    /// The letter, word or block at a place.
    fn grain_at(&self, spot: Spot, grain: Grain) -> (Spot, Spot) {
        let range = match grain {
            Grain::Letter => spot.at..spot.at,
            Grain::Word => self.editor.word(spot),
            Grain::Block => 0..self.leaf(spot.text).map_or(0, length),
        };
        let place = |at| Spot { at, ..spot };
        (place(range.start), place(range.end))
    }

    fn leaf(&self, key: u64) -> Option<&Node> {
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        leaves.into_iter().find(|node| node.key() == key)
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.sizing.is_some() {
            return self.size(event, cx);
        }
        let Some(Drag { grain, first }) = &self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let (grain, first) = (*grain, *first);
        // Past the edge the text scrolls along.
        // ponytail: only while the mouse moves, add a timer when holding still has to scroll too.
        let view = self.list.viewport_bounds();
        if event.position.y < view.top() {
            self.list.scroll_by(event.position.y - view.top());
        } else if event.position.y > view.bottom() {
            self.list.scroll_by(event.position.y - view.bottom());
        }
        let nearest = self.places.borrow().nearest(event.position);
        let Some((spot, upstream)) = nearest else {
            return;
        };
        let here = self.grain_at(spot, grain);
        let (start, _) = self.in_order(first.0, here.0);
        let (anchor, head) = if start == first.0 {
            (first.0, here.1)
        } else {
            (first.1, here.0)
        };
        if self.editor.selection() == (Selection { anchor, head }) {
            return;
        }
        self.select(anchor, head, upstream, window, cx);
        // The mouse decides where to scroll.
        self.reveal = false;
    }

    /// Files that were dropped go where the mouse is.
    fn drop(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if self.about.plain {
            return;
        }
        self.focus.focus(window, cx);
        self.popup = None;
        self.drop_at(files.paths().to_vec(), window.mouse_position(), window, cx);
    }

    fn drop_at(
        &mut self,
        files: Vec<PathBuf>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finish_composing(After::Drop(files.clone(), at), window, cx) {
            return;
        }
        let nearest = self.places.borrow().nearest(at);
        if let Some((spot, upstream)) = nearest {
            self.select(spot, spot, upstream, window, cx);
        }
        self.take_in(RichTextEvent::Files(files), window, cx);
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.end_sizing(window, cx) {
            return;
        }
        if self.drag.take().is_none() {
            return;
        }
        let Selection { anchor, head } = self.editor.selection();
        if event.click_count == 1 && !event.modifiers.shift && self.open_whole(window, cx) {
            return;
        }
        if event.click_count == 2
            && let Some(at) = self.selected_macro()
        {
            return self.set_up(at, Came::Before, window, cx);
        }
        if anchor != head || event.click_count != 1 {
            return;
        }
        if let Some((url, on)) = self.link_at(event.position) {
            if event.modifiers.secondary(cx) {
                return self.go_to_link(&url, cx);
            }
            self.popup = Some(Popup::Link {
                url,
                link: LinkTo { on, card: None },
            });
            cx.notify();
        }
    }

    /// The link under the mouse. Next to a link is not on it, also when the caret touches it.
    fn link_at(&self, at: Point<Pixels>) -> Option<(String, Selection)> {
        let places = self.places.borrow();
        let (spot, _) = places.nearest(at)?;
        let text = self.text(spot.text)?;
        let leaf = places.leaves.get(&spot.text)?;
        let links = links(text);
        let (url, range) = links.into_iter().find(|(_, it)| leaf.is_on(it, at))?;
        let on = whole(spot.text, range);
        // On a page it can be a place in the text itself.
        let opens = adf::is_safe_link(url) || self.is_on_page() && url.starts_with('#');
        opens.then(|| (url.into(), on))
    }

    // Drawing.

    fn marked(&self, node: &Node, window: &Window) -> Marked {
        let Selection { anchor, head } = self.editor.selection();
        let key = node.key();
        let mut marked = Marked::default();
        if head.text == key {
            let focused = self.focus.is_focused(window);
            let shows = focused && self.blink && anchor == head;
            marked.caret = shows.then_some((head.at, self.upstream));
            marked.reveal = self.reveal.then_some((head.at, self.upstream));
            let composing = self.editor.composing();
            marked.composing = composing
                .filter(|(text, _)| *text == key)
                .map(|(_, range)| range);
        }
        if let Some((range, goes_on)) = self.selected.get(&key) {
            marked.selected = Some(range.clone());
            marked.goes_on = *goes_on;
        }
        marked.found = self.found_in(key);
        marked
    }
}

impl RichText {
    fn find_selected(&mut self) {
        self.selected.clear();
        if self.is_on_page() {
            self.chosen_blocks = self.blocks_here();
        }
        self.cells = self.editor.selected_lines();
        if self.editor.has_cells() {
            // Those are filled as a whole.
            return;
        }
        self.cells = None;
        let Selection { anchor, head } = self.editor.selection();
        if anchor == head {
            return;
        }
        let (first, last) = self.in_order(anchor, head);
        let mut leaves = Vec::new();
        add_leaves(self.editor.nodes(), &mut leaves);
        let mut selected = HashMap::new();
        let from = leaves.iter().skip_while(|node| node.key() != first.text);
        for node in from {
            let key = node.key();
            let start = if key == first.text { first.at } else { 0 };
            let is_last = key == last.text;
            let end = if is_last { last.at } else { length(node) };
            selected.insert(key, (start..end, !is_last));
            if is_last {
                break;
            }
        }
        self.selected = selected;
    }

    /// Everything that listens to the keyboard and the mouse outside of one element.
    fn listen(this: &Entity<Self>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        media::listen(this, window, cx);
        let RichText {
            focus,
            drag,
            sizing,
            ..
        } = this.read(cx);
        let (focus, is_dragging) = (focus.clone(), drag.is_some() || sizing.is_some());
        let handler = ElementInputHandler::new(bounds, this.clone());
        window.handle_input(&focus, handler, cx);
        if !is_dragging {
            return;
        }
        let view = this.downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let _ = view.update(cx, |this, cx| this.mouse_move(event, window, cx));
            }
        });
        let view = this.downgrade();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let _ = view.update(cx, |this, cx| this.mouse_up(event, window, cx));
            }
        });
    }

    /// A table that is wider than the text scrolls to the caret by itself.
    fn reveal_sideways(&mut self, window: &mut Window) {
        let head = self.editor.selection().head;
        let Some(caret) = self.caret_bounds(head, self.upstream) else {
            return;
        };
        let around: Vec<u64> = self.around().iter().map(|node| node.key()).collect();
        for handle in around.iter().filter_map(|key| self.sideways.get(key)) {
            const ROOM: Pixels = px(16.);
            let (view, mut offset) = (handle.bounds(), handle.offset());
            if caret.left() - ROOM < view.left() {
                offset.x += view.left() - caret.left() + ROOM;
            } else if caret.right() + ROOM > view.right() {
                offset.x -= caret.right() + ROOM - view.right();
            }
            offset.x = offset.x.clamp(-handle.max_offset().x, px(0.));
            if offset != handle.offset() {
                handle.set_offset(offset);
                window.refresh();
            }
        }
    }

    /// Whether the list draws this block now. Then it scrolls into view by itself.
    fn is_near(&self, index: usize) -> bool {
        // Nothing is drawn yet. One that grows starts at its top, or it doesn't find its height.
        if self.list.viewport_bounds().size.height <= px(0.) {
            return self.about.grows;
        }
        let (top, index) = (self.list.logical_scroll_top().item_ix, self.row(index));
        let mut above = (top..index).rev();
        // A block that was just made has no bounds yet.
        let above = above.find_map(|above| self.list.bounds_for_item(above));
        let bottom = self.list.viewport_bounds().bottom();
        index >= top && above.is_none_or(|above| above.top() <= bottom)
    }

    /// Follows the height of what was drawn, one frame later. The list itself doesn't know it: it
    /// counts a paragraph as one line, also when that wraps. `true` when it is another height.
    fn grow(&mut self, most: Pixels, cx: &mut Context<Self>) -> bool {
        if !self.about.grows {
            return false;
        }
        let last = self.row(self.listed.len().saturating_sub(1));
        let last = self.list.bounds_for_item(last);
        let above = self.list.scroll_px_offset_for_scrollbar().y;
        let height = last.map(|it| it.bottom() - self.list.viewport_bounds().top() - above);
        // The last one isn't drawn yet, so there is more than fits.
        let height = Some(height.unwrap_or(most));
        let is_other = self.height != height;
        if is_other {
            self.height = height;
            let this = cx.weak_entity();
            cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
        }
        is_other
    }

    fn is_blank(&self) -> bool {
        matches!(self.editor.nodes(), [Node::Text(it)]
            if it.kind == TextKind::Paragraph && it.line.is_empty())
    }
}

impl Render for RichText {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        self.find_selected();
        // They stand where the caret was in the last frame.
        let head = self.editor.selection().head;
        self.last_caret = self.caret_bounds(head, self.upstream).or(self.last_caret);
        let popup = self.draw_popup(window, cx);
        let menu = self.draw_lines_menu();
        if !cx.has_active_drag() {
            self.landing = None;
            self.is_moving = false;
            self.drop_to = None;
        }
        let landing = self.draw_landing(cx);
        let find = self.draw_find(cx);
        let suggest = self.draw_suggestions(window, cx);
        let floating = self.floating_toolbar(window, cx);
        let old = self.places.replace(Geometry::default());
        // The end of the selection can be in the block after it.
        let (from, to) = self.in_order(self.editor.selection().anchor, head);
        let mut ends = [from.text, to.text].into_iter();
        let key = ends.find(|key| matches!(self.leaf(*key), Some(Node::Whole(_))));
        let leaf = key.and_then(|key| Some((key, old.leaves.get(&key)?)));
        self.whole_width = leaf.map(|(key, it)| (key, it.bounds.size.width));
        if self.reveal
            && let Some(item_ix) = self.listed.iter().position(|node| holds(node, head.text))
            && !self.is_near(item_ix)
        {
            let offset_in_item = px(0.);
            self.list.scroll_to(ListOffset {
                item_ix: self.row(item_ix),
                offset_in_item,
            });
        }
        let half = window.viewport_size().height / 2.;
        let this = cx.entity();
        let after = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                this.update(cx, |this, cx| {
                    let grew = this.grow(half, cx);
                    this.measure(bounds, window, cx);
                    this.come_closer(window, cx);
                    this.land(grew, window, cx);
                    if let Some(since) = this.since.take() {
                        println!("typing: {:?}", since.elapsed());
                    }
                    // In a box of another height the caret can be out of sight again.
                    if !grew && std::mem::take(&mut this.reveal) {
                        this.reveal_sideways(window);
                    }
                });
                RichText::listen(&this, bounds, window, cx);
            },
        );
        let places = self.places.clone();
        let selection = self.editor.selection();
        let (plain, grows, page) = (self.about.plain, self.about.grows, self.about.page);
        // On a page the hint scrolls along with its line.
        let hint = (self.is_blank() && !page).then(|| {
            div()
                .absolute()
                .map(|hint| {
                    if self.is_small {
                        hint.top_1()
                    } else {
                        hint.top_3()
                    }
                })
                .map(|hint| {
                    if grows {
                        hint.left(SIDE)
                    } else {
                        hint.left_4()
                    }
                })
                .text_sm()
                .line_height(gpui_kit::relative(READING))
                .text_color(roles.text_muted)
                .child(self.about.hint.clone())
        });
        let focused = self.focus.is_focused(window);
        let least = match () {
            () if plain => px(0.),
            () if self.is_small => LINE + px(8.),
            () => LINE * 3. + px(24.),
        };
        let has_toolbar = !plain && !self.is_small;
        let toolbar = (has_toolbar && !self.is_unpinned).then(|| self.toolbar(window, cx));
        let blocks = |this: &Self, cx: &mut Context<Self>| {
            let item =
                cx.processor(|this: &mut Self, row, window, cx| this.draw_row(row, window, cx));
            list(this.list.clone(), item)
        };
        let text = div()
            .id("editor")
            .key_context(CONTEXT)
            .test_support()
            .track_focus(&self.focus)
            .role(Role::MultilineTextInput)
            .aria_label(self.about.name.clone())
            .a11y_synthetic_children(move |builder| {
                let places = places.borrow();
                let anchor = places.a11y_position(selection.anchor);
                let focus = places.a11y_position(selection.head);
                if let Some((anchor, focus)) = anchor.zip(focus) {
                    let selection = gpui_kit::accesskit::TextSelection { anchor, focus };
                    builder.parent_node().set_text_selection(selection);
                }
            })
            .on_action(cx.listener(|this, Do(command), window, cx| {
                // The title of an expand is an input of its own, in the text.
                if this.focus.is_focused(window) {
                    this.run(command, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_drag_move(
                cx.listener(|this, drag: &DragMoveEvent<ExternalPaths>, window, cx| {
                    let takes = !this.about.plain && !this.about.no_files;
                    let is_over = new_files::follow(drag, window, cx) && takes;
                    new_files::set_over(&cx.weak_entity(), is_over, cx);
                }),
            )
            .on_drop(cx.listener(Self::drop))
            .on_drag_move(
                cx.listener(|this, drag: &DragMoveEvent<MovingBlocks>, _, cx| {
                    this.drag_blocks(drag, cx);
                }),
            )
            .relative()
            .w_full()
            .cursor(CursorStyle::IBeam)
            .map(|text| match () {
                // The letters stay where the heading had them.
                () if plain => {
                    let line = self.item(0, None, window, cx);
                    text.child(div().w_full().px(px(7.)).py(px(3.)).child(line))
                }
                () if grows => {
                    let room = px(if self.is_small { 8. } else { 24. });
                    let blocks = blocks(self, cx).w_full().min_h(least).max_h(half).px(SIDE);
                    let blocks = match self.height {
                        Some(height) => blocks.h((height + room).max(least).min(half)),
                        None => blocks.with_sizing_behavior(ListSizingBehavior::Infer),
                    };
                    text.child(blocks.py(room / 2.))
                }
                () if page => text
                    .flex_1()
                    .min_h_0()
                    .child(blocks(self, cx).size_full().pb(BELOW)),
                () => text
                    .flex_1()
                    .min_h_0()
                    .child(blocks(self, cx).size_full().px_4().py_3()),
            })
            .children(hint)
            .child(after.absolute().inset_0())
            .children(menu)
            .children(suggest)
            .when(self.is_moving, |text| {
                // Over pictures too, which take the mouse from what is below them.
                let area = div()
                    .id("block-drop-area")
                    .absolute()
                    .inset_0()
                    .block_mouse_except_scroll()
                    .on_drop(cx.listener(|this, moving: &MovingBlocks, window, cx| {
                        this.drop_blocks(moving, window, cx);
                    }));
                text.child(area)
            })
            .children(landing)
            .children(find)
            .when(!plain, |text| text.vertical_scrollbar(&self.list));
        v_flex()
            .relative()
            .w_full()
            .when(!plain && !grows, |editor| editor.h_full().min_h_0())
            .when(!page, |editor| {
                editor
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(roles.line_input)
                    .bg(roles.raised)
            })
            .text_color(roles.text)
            .children(toolbar)
            .child(text)
            .children(popup)
            .children(floating)
            // The caret is enough on a page, which nothing stands next to.
            .when(focused && !page, |editor| {
                editor.child(focus_ring(roles.focus, cx))
            })
            .when(new_files::is_over(&cx.weak_entity(), cx), |editor| {
                let hint = new_files::drop_hint("drop-in-text", "Drop to put it in the text", cx);
                editor.child(focus_ring(roles.accent_text, cx)).child(hint)
            })
    }
}

fn has_files(nodes: &[Node]) -> bool {
    let mut has_any = false;
    with_new_pictures(nodes.to_vec(), &mut |_, _| {
        has_any = true;
        None
    });
    has_any
}

/// The links in a text. One that is partly bold is still one link.
fn links(text: &TextNode) -> Vec<(&str, Range<usize>)> {
    let mut links: Vec<(&str, Range<usize>)> = Vec::new();
    for span in &text.line.spans {
        let Some(url) = &span.marks.link else {
            continue;
        };
        match links.last_mut() {
            Some((last, range)) if last == url && range.end == span.range.start => {
                range.end = span.range.end;
            }
            _ => links.push((url, span.range.clone())),
        }
    }
    links
}

fn whole(text: u64, range: Range<usize>) -> Selection {
    let place = |at| Spot { text, at };
    Selection {
        anchor: place(range.start),
        head: place(range.end),
    }
}

fn is_table(node: &Node) -> bool {
    matches!(node, Node::Holder(it) if it.kind == Holder::Table)
}

fn holds(node: &Node, key: u64) -> bool {
    node.key() == key || node.children().iter().any(|node| holds(node, key))
}

/// Input methods count in UTF-16, and only see the text that the caret is in.
fn to_utf16(text: &str, at: usize) -> usize {
    text[..text.floor_char_boundary(at)].encode_utf16().count()
}

fn from_utf16(text: &str, at: usize) -> usize {
    let mut count = 0;
    for (index, letter) in text.char_indices() {
        if count >= at {
            return index;
        }
        count += letter.len_utf16();
    }
    text.len()
}

impl RichText {
    fn caret_text(&self) -> (u64, String) {
        let key = self.editor.selection().head.text;
        let text = self.text(key).map(|it| it.line.text.clone());
        (key, text.unwrap_or_default())
    }
}

impl EntityInputHandler for RichText {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, text) = self.caret_text();
        let range = from_utf16(&text, range.start)..from_utf16(&text, range.end);
        *adjusted = Some(to_utf16(&text, range.start)..to_utf16(&text, range.end));
        text.get(range).map(Into::into)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let Selection { anchor, head } = self.editor.selection();
        let (key, text) = self.caret_text();
        // A selection over several blocks can't be told, but typing goes over it all the same.
        let anchor = if anchor.text == key {
            anchor.at
        } else {
            head.at
        };
        let (anchor, head) = (to_utf16(&text, anchor), to_utf16(&text, head.at));
        Some(UTF16Selection {
            range: anchor.min(head)..anchor.max(head),
            reversed: head < anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let (key, range) = self.editor.composing()?;
        let text = &self.text(key)?.line.text;
        Some(to_utf16(text, range.start)..to_utf16(text, range.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.stop_composing();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What was being composed goes away by itself.
        if let Some(range) = range
            && self.editor.composing().is_none()
        {
            let (key, text) = self.caret_text();
            let place = |at| Spot {
                text: key,
                at: from_utf16(&text, at),
            };
            self.editor.select(Selection {
                anchor: place(range.start),
                head: place(range.end),
            });
        }
        self.act(Act::Type(new.into()), window, cx);
        self.go_on(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (_, text) = self.caret_text();
        let replaces =
            range.map(|range| from_utf16(&text, range.start)..from_utf16(&text, range.end));
        let replaces = replaces.filter(|_| self.editor.composing().is_none());
        let act = Act::Compose {
            text: new.into(),
            replaces,
        };
        self.act(act, window, cx);
        if let (Some((key, whole)), Some(selected)) = (self.editor.composing(), selected) {
            let place = |at| Spot {
                text: key,
                at: whole.start + from_utf16(new, at),
            };
            self.editor.select(Selection {
                anchor: place(selected.start),
                head: place(selected.end),
            });
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (key, text) = self.caret_text();
        let at = from_utf16(&text, range.start);
        self.caret_bounds(Spot { text: key, at }, false)
    }

    fn character_index_for_point(
        &mut self,
        to: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (key, text) = self.caret_text();
        let (spot, _) = self.places.borrow().nearest(to)?;
        (spot.text == key).then(|| to_utf16(&text, spot.at))
    }

    fn accepts_text_input(&self, window: &mut Window, _: &mut Context<Self>) -> bool {
        self.focus.is_focused(window) && self.after.is_empty()
    }
}

fn add_leaves<'a>(nodes: &'a [Node], leaves: &mut Vec<&'a Node>) {
    for node in nodes {
        match node {
            Node::Holder(it) => add_leaves(&it.children, leaves),
            node => leaves.push(node),
        }
    }
}

/// How many places a text or block has, minus one.
fn length(node: &Node) -> usize {
    match node {
        Node::Text(it) => it.line.text.len(),
        _ => 1,
    }
}
