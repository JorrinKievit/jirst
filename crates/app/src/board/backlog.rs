//! The backlog of the open board: its sprints or columns below each other, in one list.
//!
//! It is another way to look at the same board, so it shares the filters, the selection and
//! everything that keys do with [`BoardArea`].

mod boundary;
mod drag;
mod epics;
mod groups;
mod list;
mod row;
mod settings;
#[cfg(test)]
mod tests;
mod versions;

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::{
    Context, FocusHandle, Pixels, Size, Window, component::VirtualListScrollHandle, point, px, size,
};
use jirst_core::{
    backlog::{self, BacklogPage, Dropped, List, ListKind, Spot},
    board::Sprint,
    edits, rank,
};

use super::{BoardArea, BoardEvent, End, Note, Nothing, Open, Step, create};
use crate::{
    shell::thousands,
    shortcuts::{BackInBacklog, TabInBacklog},
};
pub use boundary::Boundary;
pub use drag::Hand;
pub(super) use groups::Groups;
pub use groups::{GroupEvent, WIDTH};
pub use list::amount;
pub use row::Editing;

/// The name of a list, with room above it that keeps the lists apart.
const HEAD: f32 = 56.;
/// The same with the goal of the sprint below it.
const HEAD_GOAL: f32 = 76.;
const ROW: f32 = 36.;
const COMPACT: f32 = 28.;
/// What an empty list says.
const NOTHING: f32 = 44.;
/// "+ Create", with room below it.
const NEW: f32 = 40.;
/// Below the open field.
const GAP_BELOW: f32 = 8.;
/// The field that it opens.
const FORM: f32 = 88.;

/// One line of the page. The numbers are places in [`BacklogPage::lists`] and in its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Head(usize),
    Row(usize, usize),
    Subtask(usize, usize, usize),
    /// Instead of the rows.
    Nothing(usize),
    /// The open field for a new work item, above a row or at the end.
    Form(usize),
    New(usize),
}

impl Line {
    fn list(self) -> usize {
        match self {
            Line::Head(list) | Line::Row(list, _) | Line::Subtask(list, ..) => list,
            Line::Nothing(list) | Line::Form(list) | Line::New(list) => list,
        }
    }
}

/// What stays the same when the page is worked out again.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum LineId {
    Head(ListKind),
    Item(u64),
    Nothing(ListKind),
    Form,
    New(ListKind),
}

/// The page, and where everything on it is. Every line has a height that is known before it is
/// drawn, so nothing has to be measured to find a place.
pub(super) struct Shown {
    pub page: Option<BacklogPage>,
    /// Those that have a list, by id. The settings don't know a sprint of another board.
    sprints: HashMap<u64, Sprint>,
    lines: Vec<Line>,
    /// The top of each line, and the bottom of the last one.
    tops: Vec<f32>,
    sizes: Rc<Vec<Size<Pixels>>>,
    pub scroll: VirtualListScrollHandle,
    /// The first line that is drawn, and the one after the last.
    drawn: Cell<(usize, usize)>,
    /// Tab goes on from this line once it is drawn, into it or back to the one above it.
    next: Option<Next>,
}

struct Next {
    line: usize,
    handle: FocusHandle,
    is_back: bool,
}

impl Shown {
    pub fn new() -> Shown {
        Shown {
            page: None,
            sprints: HashMap::new(),
            lines: Vec::new(),
            tops: vec![0.],
            sizes: Rc::default(),
            scroll: VirtualListScrollHandle::new(),
            drawn: Cell::default(),
            next: None,
        }
    }

    fn list(&self, at: usize) -> Option<&List> {
        self.page.as_ref()?.lists.get(at)
    }

    /// The work item on a line.
    fn item(&self, line: Line) -> Option<u64> {
        match line {
            Line::Row(list, row) => Some(self.list(list)?.rows.get(row)?.id),
            Line::Subtask(list, row, at) => {
                self.list(list)?.rows.get(row)?.subtasks.get(at).copied()
            }
            _ => None,
        }
    }

    fn id(&self, line: Line) -> Option<LineId> {
        let kind = self.list(line.list())?.kind;
        Some(match line {
            Line::Head(_) => LineId::Head(kind),
            Line::Row(..) | Line::Subtask(..) => LineId::Item(self.item(line)?),
            Line::Nothing(_) => LineId::Nothing(kind),
            Line::Form(_) => LineId::Form,
            Line::New(_) => LineId::New(kind),
        })
    }

    /// The line at this height of the page.
    fn line_at(&self, y: f32) -> Option<usize> {
        let below = self.tops.partition_point(|top| *top <= y);
        let at = below
            .saturating_sub(1)
            .min(self.lines.len().checked_sub(1)?);
        Some(at)
    }

    /// How far down it is scrolled.
    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn scroll_to(&self, y: f32) {
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, px(-y.max(0.))));
    }

    /// From a place in the window to one on the page.
    fn on_page(&self, y: Pixels) -> f32 {
        f32::from(y - self.scroll.bounds().top()) + self.scrolled()
    }

    /// Scrolls until this line is in view, below the name that stays on top.
    fn reveal(&self, at: usize) {
        let (top, bottom) = (self.tops[at], self.tops[at + 1]);
        let height = f32::from(self.scroll.bounds().size.height);
        let scrolled = self.scrolled();
        if top - list::STUCK < scrolled {
            self.scroll_to(top - list::STUCK);
        } else if height > 0. && bottom > scrolled + height {
            self.scroll_to(bottom - height);
        }
    }

    /// The list whose name stays on top. The first one is there by itself until it is scrolled away.
    fn stuck(&self) -> Option<usize> {
        let scrolled = self.scrolled();
        let list = self.lines.get(self.line_at(scrolled)?)?.list();
        let top = self.tops[self.lines_of(list).start];
        (scrolled > top + list::GAP).then_some(list)
    }

    /// The lines of one list.
    fn lines_of(&self, list: usize) -> std::ops::Range<usize> {
        let start = self.lines.partition_point(|line| line.list() < list);
        start..self.lines.partition_point(|line| line.list() <= list)
    }

    /// The line of a work item, or of the row that it is folded in.
    fn line_of(&self, item: u64) -> Option<usize> {
        let own = |line: &Line| self.item(*line) == Some(item);
        let holds = |line: &Line| match line {
            Line::Row(list, row) => {
                let row = self.list(*list).and_then(|list| list.rows.get(*row));
                row.is_some_and(|row| row.subtasks.contains(&item))
            }
            _ => false,
        };
        let mut lines = self.lines.iter();
        let at = lines.position(own);
        at.or_else(|| self.lines.iter().position(holds))
    }

    /// The items in the order of the screen: those that show and, with `folded`, the others too.
    pub fn items(&self, folded: bool) -> Vec<u64> {
        if !folded {
            return self.lines.iter().filter_map(|it| self.item(*it)).collect();
        }
        let lists = self.page.iter().flat_map(|page| &page.lists);
        let rows = lists.flat_map(|list| &list.rows);
        rows.flat_map(|row| std::iter::once(row.id).chain(row.subtasks.iter().copied()))
            .collect()
    }
}

/// The lines of a page, with their heights.
fn lay_out(open: &Open, adding: Option<&create::Spot>) -> (Vec<Line>, Vec<f32>) {
    let (mut lines, mut tops) = (Vec::new(), vec![0.]);
    let Some(page) = &open.backlog.page else {
        return (lines, tops);
    };
    let view = &open.view.backlog;
    let open_parents: std::collections::HashSet<u64> = view.open_parents.iter().copied().collect();
    let row_height = if view.compact { COMPACT } else { ROW };
    let mut end = 0.;
    let mut add = |line, height: f32| {
        lines.push(line);
        end += height;
        tops.push(end);
    };
    for (at, list) in page.lists.iter().enumerate() {
        let has_goal = open.sprint(list.kind).is_some_and(|it| goal(it).is_some());
        add(Line::Head(at), if has_goal { HEAD_GOAL } else { HEAD });
        if view.collapsed.contains(&list.kind) {
            continue;
        }
        let adding = adding.filter(|it| it.list == Some(list.kind));
        let before = adding.and_then(|it| it.before);
        let before = before.filter(|id| list.rows.iter().any(|row| row.id == *id));
        for (row_at, row) in list.rows.iter().enumerate() {
            if before == Some(row.id) {
                add(Line::Form(at), FORM);
            }
            add(Line::Row(at, row_at), row_height);
            if open_parents.contains(&row.id) {
                for subtask in 0..row.subtasks.len() {
                    add(Line::Subtask(at, row_at, subtask), row_height);
                }
            }
        }
        if list.rows.is_empty() {
            add(Line::Nothing(at), NOTHING);
        }
        match adding {
            Some(_) if before.is_none() => add(Line::Form(at), FORM),
            _ => add(Line::New(at), NEW),
        }
    }
    (lines, tops)
}

/// The goal on one line, if there is one.
fn goal(sprint: &Sprint) -> Option<String> {
    let goal = sprint.goal.as_deref()?.split_whitespace();
    Some(goal.collect::<Vec<_>>().join(" ")).filter(|goal| !goal.is_empty())
}

impl Open {
    pub(super) fn sprint(&self, list: ListKind) -> Option<&Sprint> {
        match list {
            ListKind::Sprint(id) => self.backlog.sprints.get(&id),
            _ => None,
        }
    }

    /// Takes over a page. What someone is looking at stays where it is.
    fn take_page(&mut self, page: Option<BacklogPage>, adding: Option<&create::Spot>) {
        let old = &self.backlog;
        let scrolled = old.scrolled();
        // With the first line in view that is still there.
        let first = old.line_at(scrolled).filter(|_| scrolled > 0.);
        let in_view = first.map(|first| {
            let lines = old.lines.iter().enumerate().skip(first);
            let lines = lines.filter_map(|(at, line)| Some((old.id(*line)?, old.tops[at])));
            lines.take(200).collect::<Vec<_>>()
        });
        if let Some(page) = page {
            self.backlog.page = Some(page);
        }
        let (lines, tops) = lay_out(self, adding);
        let shown = &mut self.backlog;
        let sizes = tops.windows(2).map(|it| size(px(0.), px(it[1] - it[0])));
        shown.sizes = Rc::new(sizes.collect());
        (shown.lines, shown.tops) = (lines, tops);
        if let Some(in_view) = in_view {
            let ids = shown.lines.iter().enumerate();
            let ids = ids.filter_map(|(at, line)| Some((shown.id(*line)?, at)));
            let ids: HashMap<LineId, usize> = ids.collect();
            let stayed = in_view
                .iter()
                .find_map(|(id, was)| Some((*ids.get(id)?, *was)));
            if let Some((at, was)) = stayed {
                shown.scroll_to(scrolled + shown.tops[at] - was);
            }
        }
    }

    /// What stays selected. A row that is gone gives its place to the next one.
    fn keep_selected(&mut self, before: &[u64]) {
        let now = self.backlog.items(true);
        let here: std::collections::HashSet<u64> = now.iter().copied().collect();
        let Some(last) = self.selection.last() else {
            return;
        };
        if self.selection.is_several() {
            self.selection.keep(|id| here.contains(&id));
            if !self.selection.ids().is_empty() {
                return;
            }
        }
        if here.contains(&last) {
            return self.selection.only(Some(last));
        }
        let was = before.iter().position(|id| *id == last);
        let next = was.and_then(|was| {
            let below = before[was..].iter();
            let mut nearest = below.chain(before[..was].iter().rev());
            nearest.find(|id| here.contains(id)).copied()
        });
        self.selection.only(next);
    }
}

impl BoardArea {
    /// The backlog, while that is on the screen.
    pub fn page(&self) -> Option<&BacklogPage> {
        let open = self.open.as_ref().filter(|_| self.is_backlog)?;
        open.backlog.page.as_ref()
    }

    /// What an open field for a new work item is about.
    fn adding_spot(&self) -> Option<create::Spot> {
        let adding = self.creating.adding.as_ref()?;
        Some(adding.spot.clone())
    }

    /// Finds a place for every line again, after something opened or folded.
    pub(super) fn lay_out_backlog(&mut self) {
        let spot = self.adding_spot();
        if let Some(open) = self.open.as_mut().filter(|_| self.is_backlog) {
            open.take_page(None, spot.as_ref());
        }
    }

    /// Works out the page. Gives the queries that Jira has to answer and the spaces, or `None`
    /// before the local copy is read.
    pub(super) fn show_backlog(
        &self,
        open: &mut Open,
        cx: &mut Context<Self>,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let Some(settings) = &open.settings else {
            return Some(Default::default());
        };
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let now = (self.clock)();
        let page = backlog::build(settings, &open.view, index, names, &open.answers, now);
        let tell = (page.asks.clone(), page.spaces.clone());
        let sprints = page.lists.iter().filter_map(|list| {
            let ListKind::Sprint(id) = list.kind else {
                return None;
            };
            let known = settings.sprints.iter().find(|it| it.id == id).cloned();
            Some((id, known.or_else(|| names.sprint(&id.to_string()))?))
        });
        open.backlog.sprints = sprints.collect();
        let before = open.backlog.items(true);
        open.take_page(Some(page), self.adding_spot().as_ref());
        open.keep_selected(&before);
        let cards = open.backlog.items(true);
        if open.cards.as_ref() != Some(&cards) {
            cx.emit(BoardEvent::Cards(cards.clone()));
            open.cards = Some(cards);
        }
        Some(tell)
    }

    /// Why there is nothing to show.
    pub(super) fn no_backlog(&self, page: &BacklogPage) -> Option<Nothing> {
        use super::Action::{ClearFilters, OpenInBrowser};
        let is_unknown = page
            .notes
            .iter()
            .any(|it| matches!(it, Note::BacklogUnknown));
        if page.lists.is_empty() && is_unknown {
            return Some(Nothing {
                title: "Jira doesn't share which work items are in this backlog",
                text: "Its board and everything else work here.".into(),
                actions: &[OpenInBrowser],
            });
        }
        if page.lists.is_empty() {
            return Some(Nothing {
                title: "This board has no backlog",
                text: "Someone turned it off in Jira.".into(),
                actions: &[],
            });
        }
        let sum = |count: fn(&List) -> usize| page.lists.iter().map(count).sum::<usize>();
        let total = sum(|list| list.total);
        if total == 0 || sum(|list| list.shown) > 0 {
            return None;
        }
        Some(Nothing {
            title: "No work items match your filters",
            text: match total {
                1 => "There is 1 work item without them.".into(),
                total => format!("There are {} without them.", thousands(total as u64)),
            },
            actions: &[ClearFilters],
        })
    }

    pub(super) fn toggle_list(&mut self, list: ListKind, cx: &mut Context<Self>) {
        self.change_view(|view| super::flip(&mut view.backlog.collapsed, list), cx);
    }

    pub(super) fn toggle_subtasks(&mut self, parent: u64, cx: &mut Context<Self>) {
        self.change_view(
            |view| super::flip(&mut view.backlog.open_parents, parent),
            cx,
        );
    }

    pub(super) fn selected_rows(&self) -> Vec<u64> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let selected: std::collections::HashSet<u64> =
            open.selection.ids().iter().copied().collect();
        let mut all = open.backlog.items(true);
        all.retain(|id| selected.contains(id));
        all
    }

    /// The row that a key goes to.
    pub(super) fn next_row(&self, step: Step) -> Option<u64> {
        let shown = &self.open.as_ref()?.backlog;
        let now = self.current().and_then(|id| shown.line_of(id));
        let Some(now) = now else {
            return shown.lines.iter().find_map(|line| shown.item(*line));
        };
        let list = shown.lines[now].list();
        let first_of = |list: usize| {
            let lines = &shown.lines[shown.lines_of(list)];
            lines.iter().find_map(|line| shown.item(*line))
        };
        match step {
            Step::Next => shown.lines[now + 1..].iter().find_map(|it| shown.item(*it)),
            Step::Previous => {
                let mut above = shown.lines[..now].iter().rev();
                above.find_map(|line| shown.item(*line))
            }
            // To the next list that has something.
            Step::NextColumn => {
                let lists = shown.page.as_ref()?.lists.len();
                (list + 1..lists).find_map(first_of)
            }
            Step::PreviousColumn => (0..list).rev().find_map(first_of),
        }
    }

    /// Scrolls no further than needed to have the selected row in view, below the name that stays.
    pub(super) fn reveal_row(&mut self, cx: &mut Context<Self>) {
        let Some((open, id)) = self.open.as_ref().zip(self.current()) else {
            return;
        };
        let shown = &open.backlog;
        let Some(at) = shown.line_of(id) else { return };
        shown.reveal(at);
        cx.notify();
    }

    /// Tab, which finds only what is drawn. When that ends, it goes on with the next line that
    /// has buttons.
    pub(super) fn tab_in_backlog(
        &mut self,
        _: &TabInBacklog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window moves the focus.
        cx.propagate();
        if !self.focus.contains_focused(window, cx) {
            return;
        }
        let area = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = area.update(cx, |area, cx| {
                if !area.focus.contains_focused(window, cx) {
                    area.go_past(false, window, cx);
                }
            });
        });
    }

    /// The same with Shift, for the lines above.
    pub(super) fn back_in_backlog(
        &mut self,
        _: &BackInBacklog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.propagate();
        // Not the ring around everything, or the panel with epics.
        let is_in_lines = |area: &Self, window: &Window, cx: &Context<Self>| {
            area.focus.contains_focused(window, cx)
                && !area.focus.is_focused(window)
                && !area.is_in_groups(window, cx)
        };
        if !is_in_lines(self, window, cx) {
            return;
        }
        let area = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = area.update(cx, |area, cx| {
                if !is_in_lines(area, window, cx) {
                    area.go_past(true, window, cx);
                }
            });
        });
    }

    /// Goes on with the nearest line with buttons that isn't drawn yet.
    fn go_past(&mut self, is_back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let can_create = !self.creating.spaces.is_empty();
        let Some(open) = &mut self.open else { return };
        let shown = &mut open.backlog;
        let has_buttons = |at: &usize| match shown.lines.get(*at) {
            Some(Line::Head(_)) => true,
            Some(Line::New(_)) => can_create,
            _ => false,
        };
        let (first, end) = shown.drawn.get();
        let next = match is_back {
            true => (0..first).rev().find(has_buttons),
            false => (end..shown.lines.len()).find(has_buttons),
        };
        let Some(next) = next else { return };
        shown.reveal(next);
        let handle = cx.focus_handle();
        handle.focus(window, cx);
        shown.next = Some(Next {
            // From the line below it, Shift+Tab finds its last button.
            line: next + usize::from(is_back),
            handle,
            is_back,
        });
        cx.notify();
    }

    /// The line that Tab waits for is drawn.
    fn go_on_from(&self, window: &mut Window, cx: &mut Context<Self>) {
        let area = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = area.update(cx, |area, cx| {
                let next = area.open.as_mut().and_then(|open| open.backlog.next.take());
                match next.filter(|next| next.handle.is_focused(window)) {
                    Some(next) if next.is_back => window.focus_prev(cx),
                    Some(_) => window.focus_next(cx),
                    None => {}
                }
            });
        });
    }

    /// Moves work items to a list, as a drop there would.
    pub fn move_items(
        &mut self,
        items: &[u64],
        list: ListKind,
        spot: Spot,
        cx: &mut Context<Self>,
    ) {
        let Some((page, open)) = self.page().zip(self.open.as_ref()) else {
            return;
        };
        let Some(settings) = &open.settings else {
            return;
        };
        let (Some(index), Some(names)) = (&self.index, &self.names) else {
            return;
        };
        let items = &self.with_folded(items);
        let dropped = backlog::drop(page, settings, index, names, items, &list, spot);
        let to = page.lists.iter().find(|it| it.kind == list);
        let to = to.map(|it| it.name.clone()).unwrap_or_default();
        if dropped != Dropped::default() {
            cx.emit(BoardEvent::Planned { dropped, to });
        }
    }

    pub(super) fn shows_selected_row(&self) -> bool {
        let shown = self.open.as_ref().map(|open| &open.backlog);
        let line = shown.zip(self.current());
        line.is_some_and(|(shown, id)| shown.line_of(id).is_some())
    }

    /// Scrolls until something that ends at `bottom` in the window is on the screen.
    pub(super) fn scroll_rows_to(&self, bottom: f32, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let shown = &open.backlog;
        let below = bottom + GAP_BELOW - f32::from(shown.scroll.bounds().bottom());
        if below > 0. {
            shown.scroll_to(shown.scrolled() + below);
            cx.notify();
        }
    }

    /// Moves everything that is selected to one end of the list that it is in.
    pub fn rank_selected(&mut self, to: End, cx: &mut Context<Self>) {
        let items = self.selected_rows();
        self.rank_rows(&items, to, cx);
    }

    /// Moves each of these to one end of its own list, so none goes to another sprint.
    pub fn rank_rows(&mut self, items: &[u64], to: End, cx: &mut Context<Self>) {
        let spot = match to {
            End::Top => Spot::Top,
            End::Bottom => Spot::Bottom,
        };
        let lists = self.page().into_iter().flat_map(|page| &page.lists);
        let lists: Vec<ListKind> = lists.map(|list| list.kind).collect();
        for list in lists {
            let is_in = |id: &u64| self.list_of(*id).is_some_and(|it| it.kind == list);
            let here: Vec<u64> = items.iter().copied().filter(is_in).collect();
            if !here.is_empty() {
                self.move_items(&here, list, spot, cx);
            }
        }
    }

    /// The parent that this sub-task is folded in, on the page.
    pub fn folded_in(&self, item: u64) -> Option<u64> {
        let open = &self.open.as_ref()?.view.backlog.open_parents;
        let mut rows = self.page()?.lists.iter().flat_map(|list| &list.rows);
        let row = rows.find(|row| row.subtasks.contains(&item))?;
        (!open.contains(&row.id)).then_some(row.id)
    }

    /// The list that a work item is in, also as a sub-task.
    pub fn list_of(&self, item: u64) -> Option<&List> {
        let is_in = |list: &&List| {
            let mut rows = list.rows.iter();
            rows.any(|row| row.id == item || row.subtasks.contains(&item))
        };
        self.page()?.lists.iter().find(is_in)
    }

    /// Where a row goes for one end of its list. `None` when it is there already.
    pub(super) fn row_place(&self, item: u64, to: End) -> Option<edits::Place> {
        let page = self.page().filter(|page| page.is_ranked)?;
        let mut lists = page.lists.iter();
        // A sub-task follows its parent, and has no place of its own.
        let list = lists.find(|list| list.all.contains(&item))?;
        let ids = &list.all;
        let at = match to {
            End::Top => 0,
            End::Bottom => ids.len(),
        };
        rank::place(ids, at, &[item].into(), |_| true)
    }

    /// Goes to another row, and takes the keyboard there.
    pub(super) fn step_rows(
        &mut self,
        step: Step,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = self.next_row(step) {
            let has_one = self.current().is_some();
            match more && has_one {
                true => self.select_more(next, true, cx),
                false => {
                    if let Some(open) = &mut self.open {
                        open.selection.only(Some(next));
                    }
                }
            }
        }
        self.focus.focus(window, cx);
        self.reveal_row(cx);
    }
}
