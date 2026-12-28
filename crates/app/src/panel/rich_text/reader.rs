//! A page that fills its place and scrolls. It draws only the blocks in view, and one selection
//! goes over all of them, also over those that aren't drawn.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gpui_kit::{
    AnyElement, AnyEntity, App, AppContext, Bounds, ContentMask, Context, ElementId, Entity,
    FocusHandle, Focusable, Hitbox, HitboxBehavior, KeyDownEvent, ListAlignment, ListOffset,
    ListState, Pixels, Point, Role, SharedString, Subscription, TextLayout, Window,
    base::{
        TestSupportExt, TextSelection, TextSelectionContentKey, TextSelectionCoverage,
        TextSelectionEvent, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
        input::Copy,
    },
    canvas,
    component::{ActiveTheme, live_region::LiveRegion, scroll::ScrollableElement},
    div, list, point,
    prelude::*,
    px, size,
};
use jirst_core::adf::{self, Align, Anchor, Block, Part, Width};

use super::{
    Around, Draw, OnPage, TextKind, TickFn,
    caret::Caret,
    copying::{Copying, expands_in, lines_in},
    gap, layouts,
    letters::{self, Selected},
    scale, text_style,
    words::letter_at,
};
use crate::{
    editor::clipboard,
    shortcuts,
    theme::{ActiveRoles, fade},
};

/// What is drawn above and below the window, so that nothing appears late.
const BEYOND_VIEW: Pixels = px(400.);
/// The height of a block that was never drawn, for the scrollbar.
const USUAL_HEIGHT: Pixels = px(44.);
/// An arrow scrolls this far.
const STEP: Pixels = px(40.);

/// How much is left of what someone isn't presenting now.
const FAINT: f32 = 0.25;

/// Something above or below the text that scrolls along.
pub type EdgeFn = dyn Fn(&mut Window, &mut App) -> AnyElement;

/// A place in the text: the block, the line in it, and the letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub block: usize,
    pub line: usize,
    pub letter: usize,
}

/// Something to scroll to, in one block.
#[derive(Clone, PartialEq)]
pub(super) enum Goal {
    /// The how manieth heading with words it is in its block.
    Heading(usize),
    Anchor(String),
    Comment(String),
    /// The first mention of this account.
    Mention(String),
    /// By its [`adf::Task::at`].
    Task(usize),
}

impl Goal {
    /// Whether it is in these blocks. `headings` are in front of them in the same block.
    pub fn is_in(&self, blocks: &[Block], headings: usize) -> bool {
        if let Goal::Task(at) = self {
            return find_task(blocks, &|it| it.at == *at).is_some();
        }
        let mut found = false;
        let mut at = headings;
        adf::each_part(blocks, &mut |part| match (self, part) {
            (Goal::Heading(wanted), Part::Text(Some(_), text)) => {
                if adf::heading_words(text).is_some() {
                    found |= at == *wanted;
                    at += 1;
                }
            }
            (_, Part::Macro(it)) => found |= self.is_macro(it),
            (Goal::Anchor(_) | Goal::Comment(_) | Goal::Mention(_), Part::Text(_, text)) => {
                found |= text.iter().any(|it| self.is(it));
            }
            (Goal::Comment(id), Part::Media(it)) => found |= it.comments.contains(id),
            _ => {}
        });
        found
    }

    pub fn is_macro(&self, it: &adf::Macro) -> bool {
        matches!(self, Goal::Anchor(name) if it.anchor() == Some(name))
    }

    pub fn is(&self, inline: &adf::Inline) -> bool {
        match (self, inline) {
            (_, adf::Inline::Macro(it)) => self.is_macro(it),
            (Goal::Comment(id), adf::Inline::Text { marks, .. }) => marks.comments.contains(id),
            (Goal::Comment(id), adf::Inline::Media(it)) => it.comments.contains(id),
            (Goal::Mention(me), adf::Inline::Mention { id, .. }) => id == me,
            _ => false,
        }
    }
}

/// The first task for which `is_it` says so, by its [`adf::Task::at`].
fn find_task(blocks: &[Block], is_it: &impl Fn(&adf::Task) -> bool) -> Option<usize> {
    let within = |all: &[Vec<Block>]| all.iter().find_map(|it| find_task(it, is_it));
    blocks.iter().find_map(|block| match block {
        Block::Tasks(all) => all.iter().find(|it| is_it(it)).map(|it| it.at),
        Block::List { items, .. } => within(items),
        Block::Quote(blocks) | Block::Panel { blocks, .. } | Block::Expand { blocks, .. } => {
            find_task(blocks, is_it)
        }
        Block::Table { rows, .. } => {
            let mut cells = rows.iter().flatten();
            cells.find_map(|it| find_task(&it.blocks, is_it))
        }
        Block::Layout { columns, .. } => columns.iter().find_map(|it| find_task(&it.blocks, is_it)),
        Block::Macro(it) => it.bodies.iter().find_map(|it| find_task(it, is_it)),
        Block::Synced { blocks, .. } => find_task(blocks.as_deref().unwrap_or(&[]), is_it),
        _ => None,
    })
}

/// Confluence gives an action item to the first one that it mentions.
fn is_open_for(task: &adf::Task, account: &str) -> bool {
    let first = task.text.iter().find_map(|it| match it {
        adf::Inline::Mention { id, .. } => Some(id),
        _ => None,
    });
    !task.done && first.is_some_and(|id| id == account)
}

struct Aim {
    /// The id of the block.
    block: u64,
    goal: Goal,
    frames: u8,
    /// It came there: the row at the top then, and how far in it.
    stays_at: Option<(usize, Pixels)>,
}

/// A line that was drawn in this frame.
pub(super) struct Drawn {
    /// The id of the block, and which line of it.
    pub at: (u64, usize),
    pub run: TextSelectionRun,
    pub layout: TextLayout,
    pub align: Align,
    /// What part of the line isn't cut off.
    pub seen: Bounds<Pixels>,
}

impl Drawn {
    pub fn is_seen(&self) -> bool {
        self.seen.size.width > px(0.) && self.seen.size.height > px(0.)
    }
}

/// The text of a page, and all that has to stay while it scrolls: the place, the heights, what is
/// open and what is selected. Keep it as long as someone can come back to the page.
pub struct Reader {
    blocks: Rc<[Block]>,
    anchors: Rc<[Anchor]>,
    /// One for each block. A block keeps its id when others come before it.
    ids: Rc<[u64]>,
    next_id: u64,
    list: ListState,
    /// The width of the view and of its lines, that the heights are for.
    width: Cell<(Pixels, Pixels)>,
    /// What parts of a block remember, such as how far a table is scrolled.
    kept: RefCell<HashMap<(u64, ElementId), AnyEntity>>,
    /// The expands that are open: the block, and which line comes first in it.
    open: RefCell<HashSet<(u64, usize)>>,
    aim: RefCell<Option<Aim>>,
    /// Where the goal was drawn.
    found: Cell<Option<Pixels>>,
    /// Of the view. The list itself can't be asked while it draws.
    pub(super) height: Cell<Pixels>,
    /// How much of the view stays covered above what is drawn now, by the headings of its table.
    covered: Cell<Pixels>,
    /// Where each heading was drawn: its block, and the how manieth of that block it is.
    tops: RefCell<HashMap<(u64, usize), Pixels>>,
    in_view: Cell<Option<usize>>,
    /// The blocks that someone presents now. The others are faint.
    lit: Option<Range<usize>>,
    /// The screen around it goes from part to part with the keys that scroll here.
    keys_elsewhere: bool,
    /// Someone pressed something in a macro, see [`Reader::was_in_macro`].
    in_macro: Cell<bool>,
    /// Where the words of each comment were drawn first, in the window.
    comments: RefCell<HashMap<String, Pixels>>,
    /// The first row in view of what is selected.
    selected_at: Cell<Option<Bounds<Pixels>>>,
    pub(super) handle: TextSelectionHandle,
    /// Also the lines above and below the view of a block that is partly in it.
    pub(super) drawn: RefCell<Vec<Drawn>>,
    /// The ids of the blocks in the last frame, also of one without a line.
    pub(super) painted: RefCell<HashSet<u64>>,
    /// Where the text starts in the window, above what is in view.
    origin: Cell<Point<Pixels>>,
    /// The one it was drawn with last, for the titles in what is copied.
    pub(super) around: RefCell<Option<Rc<Around>>>,
    selected: Cell<Option<(Place, Place)>>,
    /// Someone selects with the keyboard. The window takes it away with what the mouse selected.
    pub(super) caret: Rc<Cell<Option<Caret>>>,
    /// The next frame scrolls to the caret.
    pub(super) reveals: Cell<bool>,
    /// The caret to scroll to was drawn in this frame.
    has_caret_come: Cell<bool>,
    /// What a screen reader says about the caret.
    pub(super) heard: RefCell<SharedString>,
    pub(super) focus: FocusHandle,
    _selection: Subscription,
}

/// What someone selected.
pub struct Selection {
    pub plain: String,
    pub html: String,
}

impl Reader {
    pub fn new(blocks: Rc<[Block]>, cx: &mut Context<Reader>) -> Reader {
        let handle = TextSelectionHandle::new("", cx);
        let this = cx.weak_entity();
        let reader = this.clone();
        handle.resolve_content_key_with(
            move |at, cx| {
                let reader = reader.upgrade()?;
                let reader = reader.read(cx);
                reader.key_at(at + reader.origin.get())
            },
            cx,
        );
        let focus = cx.focus_handle().tab_stop(true);
        let to = focus.clone();
        // Ctrl+C has to reach the text.
        handle.focus_with(move |window, cx| to.focus(window, cx), cx);
        let copied = this.clone();
        let copied = move |cx: &mut App| {
            let selection = copied.upgrade()?.read(cx).selection(cx)?;
            Some(selection.plain)
        };
        handle.copy_with(move |cx| copied(cx).unwrap_or_default(), cx);
        let caret = Rc::<Cell<Option<Caret>>>::default();
        let gone = caret.clone();
        // Not through the reader, which can be busy then.
        handle.clear_with(move |_| gone.set(None), cx);
        let changed = this.clone();
        let changed = handle.subscribe(
            move |event, cx| {
                if matches!(event, TextSelectionEvent::SelectionChanged(_)) {
                    let _ = changed.update(cx, |_, cx| cx.notify());
                }
            },
            cx,
        );
        let mut reader = Reader {
            blocks: Rc::new([]),
            anchors: Rc::new([]),
            ids: Rc::new([]),
            next_id: 0,
            // What the screen puts above and below the text are rows too.
            list: ListState::new(2, ListAlignment::Top, BEYOND_VIEW),
            width: Cell::default(),
            kept: RefCell::default(),
            open: RefCell::default(),
            aim: RefCell::default(),
            found: Cell::default(),
            height: Cell::default(),
            covered: Cell::default(),
            tops: RefCell::default(),
            in_view: Cell::default(),
            lit: None,
            keys_elsewhere: false,
            in_macro: Cell::default(),
            comments: RefCell::default(),
            selected_at: Cell::default(),
            handle,
            drawn: RefCell::default(),
            painted: RefCell::default(),
            origin: Cell::default(),
            around: RefCell::default(),
            selected: Cell::new(None),
            caret,
            reveals: Cell::default(),
            has_caret_come: Cell::default(),
            heard: RefCell::default(),
            focus,
            _selection: changed,
        };
        reader.show(blocks, cx);
        reader
    }

    /// A new version of the same page. What is in view stays there, and what is the same stays as
    /// it was: open, scrolled and selected.
    pub fn show(&mut self, blocks: Rc<[Block]>, cx: &mut Context<Reader>) {
        let mut ids = Vec::with_capacity(blocks.len());
        let mut kept = 0;
        let changes = changes(&self.blocks, &blocks);
        for (gone, new) in &changes {
            ids.extend(&self.ids[kept..gone.start]);
            kept = gone.end;
            let kind = std::mem::discriminant::<Block>;
            let is_same_kind = gone.len() == new.len()
                && self.blocks[gone.clone()]
                    .iter()
                    .zip(&blocks[new.clone()])
                    .all(|(one, other)| kind(one) == kind(other));
            if is_same_kind {
                // A changed paragraph is still that paragraph.
                ids.extend(&self.ids[gone.clone()]);
                for (old, new) in gone.clone().zip(new.clone()) {
                    self.move_expands(self.ids[old], &self.blocks[old], &blocks[new]);
                }
            } else {
                ids.extend(self.next_id..self.next_id + new.len() as u64);
                self.next_id += new.len() as u64;
            }
        }
        ids.extend(&self.ids[kept..]);
        // From the end, so the rows in front keep their number.
        for (gone, new) in changes.iter().rev() {
            let rows = gone.start + 1..gone.end + 1;
            match gone.len() == new.len() {
                true => self.list.remeasure_items(rows),
                false => self.list.splice(rows, new.len()),
            }
        }
        let here: HashSet<u64> = ids.iter().copied().collect();
        self.kept.get_mut().retain(|(id, _), _| here.contains(id));
        self.open.get_mut().retain(|(id, _)| here.contains(id));
        self.ids = ids.into();
        self.anchors = adf::anchors(&blocks).into();
        self.in_view.set(None);
        self.blocks = blocks;
        // For the blocks that are new.
        self.width.set(Default::default());
        cx.notify();
    }

    /// What was open in a block stays open when lines come above it. An expand is known by its title,
    /// and by its number among those with that title.
    fn move_expands(&self, id: u64, old: &Block, new: &Block) {
        let mut open = self.open.borrow_mut();
        let was_open: Vec<_> = open.extract_if(|it| it.0 == id).map(|it| it.1).collect();
        if was_open.is_empty() {
            return;
        }
        let (old, new) = (expands_in(old), expands_in(new));
        for line in was_open {
            let Some(at) = old.iter().position(|it| it.0 == line) else {
                continue;
            };
            let title = old[at].1;
            let nth = old[..at].iter().filter(|it| it.1 == title).count();
            let now = new.iter().filter(|it| it.1 == title).nth(nth);
            open.extend(now.map(|it| (id, it.0)));
        }
    }

    /// For a screen where the keys do something else than scroll.
    pub fn leave_keys(&mut self) {
        self.keys_elsewhere = true;
    }

    /// Whether the last press was in a macro. Its buttons let a click through to what is around the
    /// text. Asking clears it.
    pub fn was_in_macro(&self) -> bool {
        self.in_macro.take()
    }

    pub(super) fn press_in_macro(&self) {
        self.in_macro.set(true);
    }

    #[cfg(test)]
    pub fn lit(&self) -> Option<Range<usize>> {
        self.lit.clone()
    }

    /// Makes all blocks but these faint. `None` for none.
    pub fn light(&mut self, blocks: Option<Range<usize>>, cx: &mut Context<Reader>) {
        self.lit = blocks;
        cx.notify();
    }

    pub fn blocks(&self) -> &Rc<[Block]> {
        &self.blocks
    }

    /// The headings and the anchors, in order.
    pub fn headings(&self) -> &Rc<[Anchor]> {
        &self.anchors
    }

    /// Which of [`Reader::headings`] the text in view belongs to, as it was drawn last.
    pub fn heading_in_view(&self) -> Option<usize> {
        self.in_view.get()
    }

    /// The same, for what is drawn now.
    fn heading_drawn_last(&self) -> Option<usize> {
        let top = self.list.logical_scroll_top().item_ix;
        let edge = self.list.viewport_bounds().top() + px(1.);
        let tops = self.tops.borrow();
        let (mut found, mut nth) = (None, 0);
        for (at, it) in self.anchors.iter().enumerate() {
            if it.level.is_none() {
                continue;
            }
            // The row of a block is one more. In the first one in view the place counts, because it
            // can be a layout with all of the page in it.
            let is_above = match (it.block + 1).cmp(&top) {
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Equal => {
                    nth += 1;
                    let key = (self.ids[it.block], nth - 1);
                    tops.get(&key).is_some_and(|top| *top <= edge)
                }
                std::cmp::Ordering::Greater => break,
            };
            if is_above {
                found = Some(at);
            }
        }
        found
    }

    pub(super) fn heading_is_at(&self, heading: (u64, usize), top: Pixels) {
        let top = top - self.covered.get();
        self.tops.borrow_mut().insert(heading, top);
    }

    /// The scroll position: the row, where 0 is what is above the text, and how far in it.
    pub fn list(&self) -> &ListState {
        &self.list
    }

    /// What stands behind the `#` for this heading of a block.
    pub(super) fn name_of(&self, block: u64, heading: usize) -> Option<String> {
        let block = self.ids.iter().position(|id| *id == block)?;
        let mut all = self.anchors.iter();
        let here = all
            .by_ref()
            .filter(|it| it.block == block && it.level.is_some());
        here.into_iter().nth(heading).map(|it| it.name.clone())
    }

    /// Goes to the heading or anchor with this name, as it stands behind the `#` of an address.
    /// Not when there is none.
    pub fn scroll_to_heading(&self, name: &str, cx: &mut Context<Reader>) -> bool {
        // Someone who puts an anchor there means that one.
        let named = |it: &&Anchor| it.name == name;
        let mut all = self.anchors.iter().filter(named);
        let Some(to) = all.clone().find(|it| it.level.is_none()).or(all.next()) else {
            return false;
        };
        let goal = match to.level {
            None => Goal::Anchor(to.name.clone()),
            Some(_) => {
                let before = self.anchors.iter().take_while(|it| !std::ptr::eq(*it, to));
                let in_block = |it: &&Anchor| it.block == to.block && it.level.is_some();
                Goal::Heading(before.filter(in_block).count())
            }
        };
        self.scroll_to(to.block, goal, cx);
        true
    }

    /// Goes to the words with this comment. Not when the text has none.
    pub fn scroll_to_comment(&self, id: &str, cx: &mut Context<Reader>) -> bool {
        self.scroll_to_first(Goal::Comment(id.into()), cx)
    }

    /// Goes to the first place that mentions this account. Not when there is none.
    pub fn scroll_to_mention(&self, account: &str, cx: &mut Context<Reader>) -> bool {
        self.scroll_to_first(Goal::Mention(account.into()), cx)
    }

    /// Goes to the first action item that this account still has to do, or else to what mentions it.
    pub fn scroll_to_task(&self, account: &str, cx: &mut Context<Reader>) -> bool {
        let goal = match find_task(&self.blocks, &|it| is_open_for(it, account)) {
            Some(at) => Goal::Task(at),
            None => Goal::Mention(account.into()),
        };
        self.scroll_to_first(goal, cx)
    }

    fn scroll_to_first(&self, goal: Goal, cx: &mut Context<Reader>) -> bool {
        let mut blocks = self.blocks.iter();
        let block = blocks.position(|it| goal.is_in(std::slice::from_ref(it), 0));
        let Some(block) = block else {
            return false;
        };
        self.scroll_to(block, goal, cx);
        true
    }

    fn scroll_to(&self, block: usize, goal: Goal, cx: &mut Context<Reader>) {
        self.list.scroll_to(ListOffset {
            item_ix: block + 1,
            offset_in_item: px(0.),
        });
        self.found.set(None);
        *self.aim.borrow_mut() = Some(Aim {
            block: self.ids[block],
            goal,
            frames: 0,
            stays_at: None,
        });
        cx.notify();
    }

    /// What is selected of the text, also of blocks that aren't drawn.
    pub fn selection(&self, cx: &App) -> Option<Selection> {
        let (from, to) = self.selected(cx)?;
        let around = self.around.borrow().clone()?;
        let mut copying = Copying::new((from, to), &around, cx);
        for (index, block) in self.blocks.iter().enumerate() {
            if (from.block..=to.block).contains(&index) {
                let id = self.ids[index];
                let open = self.open.borrow();
                copying.block(index, block, &|line| open.contains(&(id, line)));
            }
        }
        let (plain, html) = copying.done();
        (!plain.trim().is_empty()).then_some(Selection { plain, html })
    }

    /// The letters that are selected, as Confluence counts them. `None` when nothing is.
    pub fn selected_letters(&self, cx: &App) -> Option<Selected> {
        let range = self.selected(cx)?;
        let around = self.around.borrow().clone()?;
        Some(letters::selected(&self.blocks, range, &around, cx))
    }

    /// Where the words of this comment are in the window, when they were drawn in this frame. That
    /// can be a bit above or below what is in view.
    pub fn top_of_comment(&self, id: &str) -> Option<Pixels> {
        self.comments.borrow().get(id).copied()
    }

    /// Where the first row in view of what is selected is in the window, once someone chose it.
    pub fn selected_at(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let is_busy = match self.has_caret() {
            true => false,
            false => self.handle.snapshot(cx)?.is_selecting(),
        };
        self.selected_at.get().filter(|_| !is_busy)
    }

    pub(super) fn selection_is_at(&self, row: Bounds<Pixels>, view: Bounds<Pixels>) {
        if self.selected_at.get().is_none() && row.bottom() > view.top() {
            self.selected_at.set(Some(row));
        }
    }

    pub(super) fn comments_are_at(&self, ids: &[String], top: Pixels) {
        let mut all = self.comments.borrow_mut();
        for id in ids {
            all.entry(id.clone()).or_insert(top);
        }
    }

    /// The first and last letter that are selected.
    pub(super) fn selected(&self, cx: &App) -> Option<(Place, Place)> {
        if let Some(caret) = self.caret.get() {
            let (anchor, at) = (self.place(caret.anchor)?, self.place(caret.at)?);
            return (anchor != at).then(|| (anchor.min(at), anchor.max(at)));
        }
        let snapshot = self.handle.snapshot(cx)?;
        let mine = |end: gpui_kit::base::TextSelectionEndpoint| {
            let is_mine = end.entity_id() == Some(self.handle.entity_id());
            let key = end.content_key().filter(|_| is_mine)?;
            self.place(key)
        };
        let (anchor, cursor) = (mine(snapshot.anchor()), mine(snapshot.cursor()));
        let start = Place {
            block: 0,
            line: 0,
            letter: 0,
        };
        let end = Place {
            block: self.blocks.len(),
            ..start
        };
        Some(match snapshot.coverage() {
            TextSelectionCoverage::Full => (start, end),
            TextSelectionCoverage::FromStart => (start, anchor.or(cursor)?),
            TextSelectionCoverage::ToEnd => (anchor.or(cursor)?, end),
            TextSelectionCoverage::Bounded => {
                let (anchor, cursor) = (anchor?, cursor?);
                (anchor.min(cursor), anchor.max(cursor))
            }
        })
    }

    /// The letters of this line that are selected.
    pub(super) fn selected_in(&self, at: (u64, usize), text: &str) -> Option<Range<usize>> {
        let (from, to) = self.selected.get()?;
        let block = self.ids.iter().position(|id| *id == at.0)?;
        letters_between((from, to), (block, at.1), text)
    }

    #[cfg(test)]
    pub(super) fn open_all(&self) {
        for (id, block) in self.ids.iter().zip(self.blocks.iter()) {
            let lines = expands_in(block).into_iter().map(|it| (*id, it.0));
            self.open.borrow_mut().extend(lines);
        }
    }

    #[cfg(test)]
    pub(crate) fn lines_in_view(&self) -> Vec<(String, Bounds<Pixels>)> {
        let drawn = self.drawn.borrow();
        let lines = drawn.iter().filter(|it| it.is_seen());
        let lines = lines.map(|it| (it.run.text().to_string(), it.seen));
        lines.collect()
    }

    /// The text of each line that was drawn, and what copying takes for it.
    #[cfg(test)]
    pub(super) fn drawn_and_counted(&self, cx: &App) -> Vec<(String, String)> {
        let around = self.around.borrow().clone().expect("it was drawn");
        let drawn = self.drawn.borrow();
        let lines = drawn.iter().map(|line| {
            let block = self.ids.iter().position(|id| *id == line.at.0).unwrap();
            let start = Place {
                block,
                line: line.at.1,
                letter: 0,
            };
            let end = Place {
                letter: usize::MAX,
                ..start
            };
            let mut copying = Copying::new((start, end), &around, cx);
            let open = |at| self.is_open((line.at.0, at));
            copying.block(block, &self.blocks[block], &open);
            let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
            (words(line.run.text()), words(&copying.done().0))
        });
        lines.collect()
    }

    pub(super) fn id_of(&self, block: usize) -> Option<u64> {
        self.ids.get(block).copied()
    }

    pub(super) fn block_of(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|it| *it == id)
    }

    pub(super) fn key_of(&self, at: Place) -> Option<TextSelectionContentKey> {
        Some(key(self.id_of(at.block)?, at.line, at.letter))
    }

    /// The letter with the caret in this line, while the page has the keyboard.
    pub(super) fn caret_in(&self, at: (u64, usize), window: &Window) -> Option<usize> {
        self.caret_at(at).filter(|_| self.focus.is_focused(window))
    }

    /// The same when the page has to scroll to it.
    pub(super) fn caret_to_show(&self, at: (u64, usize)) -> Option<usize> {
        self.caret_at(at).filter(|_| self.reveals.get())
    }

    fn caret_at(&self, (id, line): (u64, usize)) -> Option<usize> {
        let at = self.place(self.caret.get()?.at)?;
        (self.id_of(at.block) == Some(id) && at.line == line).then_some(at.letter)
    }

    /// The caret is here. Gives what has to come in view, also from below the headings of a table.
    pub(super) fn caret_came(&self, mut at: Bounds<Pixels>) -> Bounds<Pixels> {
        const ROOM: Pixels = px(8.);
        self.has_caret_come.set(true);
        let above = self.covered.get() + ROOM;
        at.origin.y -= above;
        at.size.height += above + ROOM;
        at
    }

    /// Something that someone goes to was drawn: the goal, or the caret.
    pub(super) fn has_come(&self) -> bool {
        self.is_coming() && self.has_found() || self.has_caret_come.get()
    }

    pub(super) fn place(&self, key: TextSelectionContentKey) -> Option<Place> {
        let key = key.value();
        let id = key >> (LINE_BITS + LETTER_BITS);
        let part = |shift: u32, bits: u32| (key >> shift & ((1 << bits) - 1)) as usize;
        Some(Place {
            block: self.block_of(id)?,
            line: part(LETTER_BITS, LINE_BITS),
            letter: part(0, LETTER_BITS),
        })
    }

    /// The letter that is nearest to a point in the window.
    fn key_at(&self, at: Point<Pixels>) -> Option<TextSelectionContentKey> {
        let drawn = self.drawn.borrow();
        let away = |from: Pixels, to: Pixels, at: Pixels| (from - at).max(at - to).max(px(0.));
        // What was drawn last lies on top: the first row of a table that stays in view.
        let nearest = drawn
            .iter()
            .rev()
            .filter(|it| it.is_seen())
            .min_by(|one, other| {
                let far = |it: &Drawn| {
                    let it = it.seen;
                    (
                        away(it.top(), it.bottom(), at.y),
                        away(it.left(), it.right(), at.x),
                    )
                };
                far(one)
                    .partial_cmp(&far(other))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })?;
        let letter = letter_at(&nearest.layout, nearest.align, at);
        Some(key(nearest.at.0, nearest.at.1, letter))
    }

    pub(super) fn draws(&self, line: Drawn) {
        self.drawn.borrow_mut().push(line);
    }

    /// What to scroll to in this block, and not found yet.
    pub(super) fn goal(&self, block: u64) -> Option<Goal> {
        let aim = self.aim.borrow();
        let aim = aim.as_ref().filter(|it| it.block == block)?;
        Some(aim.goal.clone())
    }

    /// Whether the way to the goal still opens the expands around it.
    pub(super) fn is_coming(&self) -> bool {
        let aim = self.aim.borrow();
        aim.as_ref().is_some_and(|aim| aim.stays_at.is_none())
    }

    /// The goal is drawn here.
    pub(super) fn found(&self, top: Pixels) {
        if self.found.get().is_none() {
            self.found.set(Some(top - self.covered.get()));
        }
    }

    /// So much stays covered above what is drawn next. Gives back what it was, for afterwards.
    pub(super) fn covers(&self, height: Pixels) -> Pixels {
        self.covered.replace(height)
    }

    fn has_found(&self) -> bool {
        self.found.get().is_some()
    }

    pub(super) fn is_open(&self, expand: (u64, usize)) -> bool {
        self.open.borrow().contains(&expand)
    }

    /// Opens an expand, or closes it.
    pub(super) fn turn(&self, expand: (u64, usize)) {
        let mut open = self.open.borrow_mut();
        if !open.remove(&expand) {
            open.insert(expand);
        }
    }

    /// Something that a part of a block remembers. The window forgets what isn't drawn.
    pub(super) fn keep<S: 'static>(
        this: &Entity<Reader>,
        key: (u64, ElementId),
        first: impl FnOnce(&mut Context<S>) -> S,
        cx: &mut App,
    ) -> Entity<S> {
        let kept = this.read(cx).kept.borrow().get(&key).cloned();
        if let Some(kept) = kept.and_then(|it| it.downcast().ok()) {
            return kept;
        }
        let kept = cx.new(first);
        let reader = this.downgrade();
        cx.observe(&kept, move |_, cx| {
            let _ = reader.update(cx, |_, cx| cx.notify());
        })
        .detach();
        let all = &this.read(cx).kept;
        all.borrow_mut().insert(key, kept.clone().into());
        kept
    }

    /// After drawing: corrects the place when the goal isn't at the top yet. A block above it may
    /// be drawn for the first time, and the goal can be deep in its block.
    fn come_closer(&self, view: Bounds<Pixels>, window: &mut Window) {
        /// Enough to open an expand, measure, and correct twice.
        const MOST_FRAMES: u8 = 6;
        let mut aim = self.aim.borrow_mut();
        let Some(it) = aim.as_mut() else {
            return;
        };
        let away = self.found.take().map(|top| top - view.top());
        let place = |list: &ListState| {
            let top = list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        };
        // It stays there while pictures above it load, until someone scrolls or closes it.
        if let Some(stays_at) = it.stays_at
            && (stays_at != place(&self.list) || away.is_none())
        {
            *aim = None;
            return;
        }
        if away.is_some_and(|away| away.abs() < px(0.5)) {
            it.stays_at = Some(place(&self.list));
            it.frames = 0;
            return;
        }
        it.frames += 1;
        // Near the end of the page it can't come to the top.
        if it.frames >= MOST_FRAMES {
            *aim = None;
            return;
        }
        if let Some(away) = away {
            self.list.scroll_by(away);
            it.stays_at = it.stays_at.map(|_| place(&self.list));
        }
        window.on_next_frame(|window, _| window.refresh());
    }

    /// Scrolls with the keyboard. Whether it was such a key.
    fn press(&self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Reader>) -> bool {
        let keys = &event.keystroke;
        let only_shift = !(keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform);
        // Space presses the link or button that has the focus.
        let is_here = self.focus.is_focused(window);
        // Some of the last lines stay in view.
        let screen = self.list.viewport_bounds().size.height * 0.9;
        let by = match keys.key.as_str() {
            _ if !only_shift || self.keys_elsewhere => return false,
            "down" => STEP,
            "up" => -STEP,
            "pagedown" => screen,
            "pageup" => -screen,
            "space" if is_here && keys.modifiers.shift => -screen,
            "space" if is_here => screen,
            "home" => {
                self.list.scroll_to(ListOffset::default());
                cx.notify();
                return true;
            }
            "end" => {
                self.list.scroll_to_end();
                cx.notify();
                return true;
            }
            _ => return false,
        };
        self.list.scroll_by(by);
        cx.notify();
        true
    }
}

/// For a screen that gives the keyboard to its page, such as after a press in a list of headings.
impl Focusable for Reader {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Which blocks are gone, and which came in their place.
fn changes(old: &[Block], new: &[Block]) -> Vec<(Range<usize>, Range<usize>)> {
    /// After more different blocks than this it stops looking for the next one that is the same.
    // ponytail: a text with 100 blocks more in one place loses what was open below it. The merge
    // of texts pairs blocks better, if that matters.
    const FARTHEST: usize = 100;
    let mut all = Vec::new();
    let (mut at, mut to) = (0, 0);
    while at < old.len() || to < new.len() {
        if old.get(at).is_some_and(|block| new.get(to) == Some(block)) {
            (at, to) = (at + 1, to + 1);
            continue;
        }
        let same = (1..=FARTHEST).find_map(|far| {
            let mut steps = (0..=far).map(|gone| (gone, far - gone));
            steps.find(|(gone, came)| {
                let block = old.get(at + gone);
                block.is_some_and(|block| new.get(to + came) == Some(block))
            })
        });
        let (gone, came) = same.unwrap_or((old.len() - at, new.len() - to));
        all.push((at..at + gone, to..to + came));
        (at, to) = (at + gone, to + came);
    }
    all
}

/// How the parts of a place fit in one number. The id of the block has the rest.
const LINE_BITS: u32 = 18;
const LETTER_BITS: u32 = 24;

fn key(id: u64, line: usize, letter: usize) -> TextSelectionContentKey {
    let most = |bits: u32| (1_u64 << bits) - 1;
    let line = (line as u64).min(most(LINE_BITS));
    let letter = (letter as u64).min(most(LETTER_BITS));
    TextSelectionContentKey::new((id << LINE_BITS | line) << LETTER_BITS | letter)
}

/// The letters of a line that are between these two places.
pub(super) fn letters_between(
    (from, to): (Place, Place),
    (block, line): (usize, usize),
    text: &str,
) -> Option<Range<usize>> {
    let here = (block, line);
    if here < (from.block, from.line) || here > (to.block, to.line) {
        return None;
    }
    // The text can be another version by now.
    let start = match here == (from.block, from.line) {
        true => text.floor_char_boundary(from.letter),
        false => 0,
    };
    let end = match here == (to.block, to.line) {
        true => text.floor_char_boundary(to.letter),
        false => text.len(),
    };
    (start < end || text.is_empty()).then_some(start..end)
}

/// Draws a page, from [`super::RichText::page`].
pub(super) struct Page {
    pub id: ElementId,
    pub reader: Entity<Reader>,
    pub around: Rc<Around>,
    pub tick: Option<Rc<TickFn>>,
    pub width: Width,
    pub label: Option<SharedString>,
    pub above: Option<Rc<EdgeFn>>,
    pub below: Option<Rc<EdgeFn>>,
}

impl Page {
    pub fn draw(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let id = self.id.clone();
        let label = self.label.clone();
        let reader = self.reader.clone();
        // Draws again when the text, the selection or something in it changes.
        let watched = reader.clone();
        let watches = ("watches", reader.entity_id());
        window.use_keyed_state(watches, cx, move |_, cx| {
            cx.observe(&watched, |_, _, cx| cx.notify())
        });
        let (focus, list, heard) = {
            let reader = reader.read(cx);
            let heard = reader.has_caret().then(|| reader.heard.borrow().clone());
            (reader.focus.clone(), reader.list.clone(), heard)
        };
        let context = match heard {
            // Escape on a link in the page is about something else.
            Some(_) if focus.is_focused(window) => shortcuts::CARET,
            _ => shortcuts::LIST,
        };
        let is_focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let ring = cx.roles().accent_text;
        let radius = cx.theme().radius;
        let (copied, pressed) = (reader.clone(), reader.clone());
        let page = canvas(
            move |bounds, window, cx| self.prepaint(bounds, window, cx),
            move |_, page, window, cx| paint(&reader, page, window, cx),
        );
        text_style(div(), TextKind::Body, cx)
            .id(id)
            .test_support()
            .track_focus(&focus)
            .key_context(context)
            .role(Role::Document)
            .when_some(label, |page, label| page.aria_label(label))
            .relative()
            .size_full()
            .text_color(cx.roles().text)
            .on_action(move |_: &Copy, window, cx| {
                let selection = copied.read(cx).selection(cx);
                let all = TextSelection::selected_text(window, cx);
                match selection.filter(|it| it.plain.trim() == all.trim()) {
                    Some(it) => {
                        // A tab at the start is an empty cell.
                        let plain = it.plain.trim_matches('\n');
                        clipboard::write(plain, &it.html, cx);
                    }
                    // More than this text is selected, or nothing.
                    None => cx.propagate(),
                }
            })
            .on_key_down(move |event, window, cx| {
                if Reader::press_caret(&pressed, event, window, cx)
                    || pressed.update(cx, |reader, cx| reader.press(event, window, cx))
                {
                    cx.stop_propagation();
                }
            })
            .child(page.size_full())
            .when_some(heard, |all, heard| {
                let heard = LiveRegion::new("caret", heard);
                all.child(div().absolute().size_0().overflow_hidden().child(heard))
            })
            // This also scrolls to what gets the focus with Tab.
            .vertical_scrollbar(&list)
            .when(is_focused, |all| {
                let ring = div().border_2().border_color(ring).rounded(radius);
                all.child(ring.absolute().inset_0())
            })
            .into_any_element()
    }

    /// Here the width is known, which decides about columns and tables.
    fn prepaint(
        self,
        view: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Hitbox) {
        let reader = self.reader.clone();
        let (state, rows) = {
            let it = reader.read(cx);
            let (from, to) = it.selected(cx).unzip();
            it.selected.set(from.zip(to));
            *it.around.borrow_mut() = Some(self.around.clone());
            it.tops.borrow_mut().clear();
            it.comments.borrow_mut().clear();
            it.selected_at.set(None);
            it.has_caret_come.set(false);
            it.height.set(view.size.height);
            (it.list.clone(), it.blocks.len() + 2)
        };
        let widths = layouts::Widths::new(view.size.width, self.width).scaled(scale(window));
        let mut page = list(state.clone(), move |row, window, cx| {
            self.row(row, rows, widths, window, cx)
        })
        .size_full()
        .into_any_element();
        page.prepaint_as_root(view.origin, view.size.into(), window, cx);
        let it = reader.read(cx);
        it.reveals.set(false);
        // The list forgets the heights with another width.
        let width = (view.size.width, widths.text);
        if it.width.replace(width) != width {
            let _ = state.with_uniform_item_height(USUAL_HEIGHT);
            window.on_next_frame(|window, _| window.refresh());
        }
        it.come_closer(view, window);
        // A list of headings beside the page was drawn before this was known.
        let now = it.heading_drawn_last();
        if it.in_view.replace(now) != now {
            window.on_next_frame(|window, _| window.refresh());
        }
        // As high as the whole text, for the selection.
        let from = it.list.scroll_px_offset_for_scrollbar().y;
        let height = view.size.height + it.list.max_offset_for_scrollbar().y;
        let whole = Bounds::new(
            view.origin + point(px(0.), from),
            size(view.size.width, height),
        );
        it.origin.set(whole.origin);
        let mask = ContentMask { bounds: view };
        let hitbox = window.with_content_mask(Some(mask), |window| {
            window.insert_hitbox(whole, HitboxBehavior::Normal)
        });
        (page, hitbox)
    }

    fn row(
        &self,
        row: usize,
        rows: usize,
        widths: layouts::Widths,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let edge = match row {
            0 => Some(&self.above),
            _ if row == rows - 1 => Some(&self.below),
            _ => None,
        };
        let centred = |width: Pixels, inside: AnyElement| {
            let inside = div().w(width).flex_none().child(inside);
            div().w_full().flex().justify_center().child(inside)
        };
        // Who can't see it hears the whole page anyway.
        let lit = self.reader.read(cx).lit.clone();
        let is_faint = lit.is_some_and(|it| !row.checked_sub(1).is_some_and(|at| it.contains(&at)));
        if let Some(edge) = edge {
            let edge = edge.as_ref().map(|edge| edge(window, cx));
            let edge = edge.unwrap_or_else(|| div().into_any_element());
            return centred(widths.text, edge)
                .when(is_faint, |it| fade(it, FAINT))
                .into_any_element();
        }
        let index = row - 1;
        let reader = self.reader.read(cx);
        // The text can be shorter since the list was made.
        let Some(block) = reader.blocks.get(index) else {
            return div().into_any_element();
        };
        let (blocks, id) = (reader.blocks.clone(), reader.ids[index]);
        let above = index.checked_sub(1).map(|at| &blocks[at]);
        let room = gap(above, block) * scale(window);
        let width = widths.of(block);
        let mut draw = Draw::new(self.id.clone(), self.around.clone(), window, cx);
        draw.tick = self.tick.clone();
        draw.page = Some(OnPage {
            reader: self.reader.clone(),
            block: id,
            line: 0,
            heading: 0,
            width,
        });
        let drawn = draw.block(&blocks[index], 0);
        let reader = self.reader.clone();
        let painted = move |_, _, _: &mut Window, cx: &mut App| {
            reader.read(cx).painted.borrow_mut().insert(id);
        };
        centred(width, drawn)
            .pt(room)
            .when(is_faint, |it| fade(it, FAINT))
            .id(("block", id))
            .child(canvas(|_, _, _| (), painted).absolute().size_0())
            .into_any_element()
    }
}

/// Draws the page, and tells the window where its text is, as one text that is as high as the page.
/// So a selection stays when its start scrolls away, and dragging past the edge scrolls.
fn paint(
    reader: &Entity<Reader>,
    (mut page, hitbox): (AnyElement, Hitbox),
    window: &mut Window,
    cx: &mut App,
) {
    reader.read(cx).drawn.borrow_mut().clear();
    reader.read(cx).painted.borrow_mut().clear();
    page.paint(window, cx);
    let it = reader.read(cx);
    let handle = it.handle.clone();
    let drawn = it.drawn.borrow();
    let seen = || drawn.iter().filter(|it| it.is_seen());
    let runs: Vec<_> = seen().map(|it| it.run.clone()).collect();
    let texts = seen().map(|it| it.seen).collect();
    drop(drawn);
    let whole = hitbox.bounds;
    let place = TextSelectionRegistration::new(hitbox, whole)
        .with_text_bounds(texts)
        .with_rendered_element(&handle, window, cx)
        .in_paint_order();
    handle.register(place, window, cx);
    // For the word under a double click.
    handle.update_runs(&runs, cx);
    if reader.read(cx).is_caret_lost() {
        let reader = reader.downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = reader.update(cx, |it, cx| {
                it.settle_caret(cx);
                cx.notify();
            });
        });
    }
}

/// Something without a size that tells the page that its goal is here.
pub(super) fn finds(reader: &Entity<Reader>) -> impl IntoElement + use<> {
    let reader = reader.clone();
    let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        reader.read(cx).found(bounds.top());
    };
    canvas(tell, |_, _, _, _| ()).absolute().size_0()
}

/// The same for a picture with comments.
pub(super) fn tells_comments(
    reader: &Entity<Reader>,
    ids: Vec<String>,
) -> impl IntoElement + use<> {
    let reader = reader.clone();
    let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        reader.read(cx).comments_are_at(&ids, bounds.top());
    };
    canvas(tell, |_, _, _, _| ()).absolute().size_0()
}

/// Counts what is passed over, so the next lines keep their number.
pub(super) fn skip(page: &mut OnPage, blocks: &[Block]) {
    page.line += lines_in(blocks);
    adf::each_part(blocks, &mut |part| {
        if let Part::Text(Some(_), text) = part {
            page.heading += usize::from(adf::heading_words(text).is_some());
        }
    });
}
