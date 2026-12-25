//! The line between a sprint and the list below it. Moving it down takes what is at the top of that
//! list into the sprint, and moving it up takes the last ones out.

use gpui_kit::{
    AnyElement, Context, CursorStyle, Div, EmptyView, IntoElement, KeyDownEvent, Keystroke, Role,
    SharedString, Subscription, Window, base::TestSupportExt, component::ActiveTheme, div,
    prelude::*, px,
};
use jirst_core::{
    backlog::{ListKind, Spot},
    facts::Fact,
};

use super::{BoardArea, Line, Shown, list::amount};
use crate::{
    board::face::counted,
    shortcuts::LINE,
    theme::{ActiveRoles, raised_shadow, ring},
};

/// The value of the drag, with the place of the list below the line.
pub struct LineInHand(pub usize);

/// A line that someone is moving.
pub struct Boundary {
    /// The place of the list below it.
    below: usize,
    /// How many go up into the sprint. Below zero they go down.
    count: isize,
    pub by_key: bool,
    /// Its keys work wherever the keyboard is, because the line itself can scroll out of view.
    _keys: Subscription,
}

impl Shown {
    /// How many rows a line between these lists goes over, when it is at this height.
    fn passed(&self, below: usize, y: f32) -> isize {
        let middle = |at: usize| (self.tops[at] + self.tops[at + 1]) / 2.;
        let count = |list: usize, is_passed: &dyn Fn(f32) -> bool| {
            let lines = self.lines_of(list);
            let rows = lines.filter(|at| matches!(self.lines[*at], Line::Row(..)));
            rows.filter(|at| is_passed(middle(*at))).count() as isize
        };
        match count(below, &|middle| middle < y) {
            0 => -count(below - 1, &|middle| middle > y),
            down => down,
        }
    }

    /// The rows that change list when this line moves over so many.
    fn taken(&self, below: usize, count: isize) -> Vec<u64> {
        let ids = |list: usize| -> Vec<u64> {
            let list = self.list(list);
            list.map_or(Vec::new(), |it| it.rows.iter().map(|row| row.id).collect())
        };
        let many = count.unsigned_abs();
        match count > 0 {
            true => ids(below).into_iter().take(many).collect(),
            false => {
                let above = ids(below - 1);
                above[above.len().saturating_sub(many)..].to_vec()
            }
        }
    }
}

impl BoardArea {
    /// Whether the row at this place of a list goes along with the line.
    pub(in crate::board) fn takes_row(&self, list: usize, row: usize) -> bool {
        let Some((line, open)) = self.boundary.as_ref().zip(self.open.as_ref()) else {
            return false;
        };
        let many = line.count.unsigned_abs();
        match line.count > 0 {
            true => list == line.below && row < many,
            false if list + 1 != line.below => false,
            false => {
                let rows = open.backlog.list(list).map_or(0, |it| it.rows.len());
                row >= rows.saturating_sub(many)
            }
        }
    }

    pub(in crate::board) fn drag_line(
        &mut self,
        below: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.open else { return };
        let shown = &open.backlog;
        let count = shown.passed(below, shown.on_page(window.mouse_position().y));
        if let Some(line) = self.boundary.as_mut().filter(|it| !it.by_key) {
            line.count = count;
            return cx.notify();
        }
        let area = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                let _ = area.update(cx, |this, cx| this.put_rows_back(window, cx));
            }
        });
        self.boundary = Some(Boundary {
            below,
            count,
            by_key: false,
            _keys: keys,
        });
        cx.notify();
    }

    /// The line is where it has to be.
    pub(in crate::board) fn drop_line(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.boundary.take() else {
            return;
        };
        let Some(open) = &self.open else { return };
        let shown = &open.backlog;
        let items = shown.taken(line.below, line.count);
        let (at, spot) = match line.count > 0 {
            true => (line.below - 1, Spot::Bottom),
            false => (line.below, Spot::Top),
        };
        let to = shown.list(at).map(|list| list.kind);
        if let Some(to) = to.filter(|_| !items.is_empty()) {
            self.move_items(&items, to, spot, cx);
        }
        self.show_news(cx);
    }

    /// Says whether the line did something with this key.
    fn line_key(
        &mut self,
        below: usize,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.boundary.as_ref().filter(|it| it.below == below);
        let now = now.map(|it| it.count);
        let by = match &*key.key {
            // Those are shortcuts for something else.
            _ if key.modifiers.modified() => return false,
            "down" => 1,
            "up" => -1,
            "enter" if now.is_some() => {
                self.back_from_line(window, cx);
                self.drop_line(cx);
                return true;
            }
            "escape" if now.is_some() => {
                self.back_from_line(window, cx);
                self.leave_line(cx);
                return true;
            }
            _ => return false,
        };
        // Nobody sees what goes along from a folded list.
        let rows = |at: usize| {
            let open = self.open.as_ref();
            let list = open.and_then(|open| Some((open.backlog.list(at)?, &open.view.backlog)));
            let list = list.filter(|(list, view)| !view.collapsed.contains(&list.kind));
            list.map_or(0, |(list, _)| list.rows.len() as isize)
        };
        let count = (now.unwrap_or(0) + by).clamp(-rows(below - 1), rows(below));
        if count == 0 {
            // Back where it was, so nothing waits for it.
            self.reveal_line(below, 0);
            self.back_from_line(window, cx);
            self.leave_line(cx);
            return true;
        }
        match self.boundary.as_mut().filter(|it| it.below == below) {
            Some(line) => line.count = count,
            None => {
                let area = cx.weak_entity();
                let keys = cx.intercept_keystrokes(move |event, window, cx| {
                    let key = event.keystroke.clone();
                    let _ = area.update(cx, |this, cx| {
                        match this.line_key(below, &key, window, cx) {
                            true => cx.stop_propagation(),
                            // Someone goes on with something else.
                            false => this.leave_line(cx),
                        }
                    });
                });
                self.boundary = Some(Boundary {
                    below,
                    count,
                    by_key: true,
                    _keys: keys,
                });
            }
        }
        self.reveal_line(below, count);
        cx.notify();
        true
    }

    /// Leaves everything where it was.
    fn leave_line(&mut self, cx: &mut Context<Self>) {
        self.boundary = None;
        self.show_news(cx);
    }

    /// The last row that goes along stays in view, or else the line itself.
    fn reveal_line(&self, below: usize, count: isize) {
        let Some(open) = &self.open else { return };
        let shown = &open.backlog;
        let taken = shown.taken(below, count);
        let edge = if count > 0 {
            taken.last()
        } else {
            taken.first()
        };
        let at = edge.and_then(|id| shown.line_of(*id));
        shown.reveal(at.unwrap_or(shown.lines_of(below).start));
    }

    /// Gives the keyboard to the rows when the line has been out of view, because then nothing has
    /// it any more.
    fn back_from_line(&self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
    }

    /// Such as "3 work items, 8 points".
    fn line_says(&self, line: &Boundary) -> Option<SharedString> {
        let open = self.open.as_ref()?;
        let items = open.backlog.taken(line.below, line.count);
        let count = counted(items.len() as u32, "work item", "work items");
        let field = open.backlog.page.as_ref()?.estimate.as_deref();
        let index = self.index.as_ref()?;
        let sum: f64 = items
            .iter()
            .filter_map(|id| match index.item(*id)?.get(field?)? {
                Fact::Number(number) => Some(*number),
                _ => None,
            })
            .sum();
        let to = open
            .backlog
            .list(line.below - usize::from(line.count > 0))?;
        let points = field.map(|field| format!(", {}", amount(sum, field)));
        Some(format!("{count}{} to {}", points.unwrap_or_default(), to.name).into())
    }

    /// The part of the name of a list that moves the line above it. Only below a sprint.
    pub(in crate::board) fn boundary(
        &self,
        below: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = &self.open.as_ref()?.backlog;
        let above = shown.list(below.checked_sub(1)?)?;
        if !matches!(above.kind, ListKind::Sprint(_)) || !shown.page.as_ref()?.is_ranked {
            return None;
        }
        let roles = cx.roles();
        let line = self.boundary.as_ref().filter(|it| it.below == below);
        let says = line
            .filter(|it| it.count != 0)
            .and_then(|it| self.line_says(it));
        let label = format!("Move the end of {}", above.name);
        let bar = div()
            .absolute()
            .left_4()
            .right_4()
            .top(px(7.))
            .h(px(2.))
            .rounded_full();
        let handle = div()
            .id(("boundary", below))
            .role(Role::Splitter)
            .aria_label(match &says {
                Some(says) => format!("{label}: {says}"),
                None => label,
            })
            .aria_description("Up and down choose work items, Enter moves them")
            .tab_index(0)
            .key_context(LINE)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h_4()
            .cursor(CursorStyle::ResizeUpDown)
            .group("boundary")
            .focus_visible(|it| it.bg(roles.page).shadow(vec![ring(roles.accent_text, 2.)]))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if this.line_key(below, &event.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_drag(LineInHand(below), |_, _, _, cx| cx.new(|_| EmptyView))
            .child(match line {
                Some(_) => bar.bg(roles.accent_text),
                None => bar
                    .invisible()
                    .bg(roles.line_input)
                    .group_hover("boundary", |it| it.visible()),
            })
            .test_support();
        Some(handle.into_any_element())
    }

    /// Where the line is now, and what goes along with it. Over the page, because the name of the
    /// list can be out of view by then.
    pub(in crate::board) fn line_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.boundary.as_ref()?;
        // A click somewhere else is something else to do.
        let is_by_key = line.by_key;
        let ends = move |line: Div, cx: &mut Context<Self>| {
            line.when(is_by_key, |line| {
                line.on_mouse_down_out(cx.listener(|this, _, _, cx| this.leave_line(cx)))
            })
        };
        if line.count == 0 {
            return None;
        }
        let shown = &self.open.as_ref()?.backlog;
        let says = self.line_says(line)?;
        let taken = shown.taken(line.below, line.count);
        let edge = match line.count > 0 {
            true => shown.tops[shown.line_of(*taken.last()?)? + 1],
            false => shown.tops[shown.line_of(*taken.first()?)?],
        };
        let height = f32::from(shown.scroll.bounds().size.height);
        let y = (edge - shown.scrolled())
            .clamp(super::list::STUCK, (height - 32.).max(super::list::STUCK));
        let roles = cx.roles();
        let pill = div()
            .id("boundary-says")
            .role(Role::Status)
            .aria_label(says.clone())
            .absolute()
            .top_1()
            .right_2()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(roles.menu)
            .shadow(raised_shadow(cx))
            .text_xs()
            .child(says);
        let line = div()
            .absolute()
            .left_4()
            .right_4()
            .top(px(y - 1.))
            .h(px(2.));
        let line = line.bg(roles.accent_text).child(pill.test_support());
        let line = ends(line, cx);
        Some(line.into_any_element())
    }
}
