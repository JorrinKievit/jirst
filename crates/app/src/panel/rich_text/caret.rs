//! A caret in a page that people only read, to select words with the keyboard: for a comment on
//! them, or to copy them. F7 turns it on, as in browsers.

use std::{collections::HashSet, ops::Range};

use gpui_kit::{
    App, Bounds, Entity, KeyDownEvent, Pixels, SharedString, Window,
    base::{TextSelection, TextSelectionContentKey},
    point, px, size,
};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    copying::Copying,
    reader::{Drawn, Place, Reader},
    words::{Row, text_rows},
};

const WIDE: Pixels = px(2.);
/// A screen reader gets no more than this of what is selected.
const MOST_HEARD: usize = 200;

/// Where it is, and where the selection starts. By the id of the block, so it stays when others
/// come before it.
#[derive(Clone, Copy)]
pub(super) struct Caret {
    pub anchor: TextSelectionContentKey,
    pub at: TextSelectionContentKey,
    /// Up and down stay below each other, also past a short line.
    x: Option<Pixels>,
    /// The key went back in the text. When it lands on what isn't shown, it goes on that way.
    is_back: bool,
}

/// The letters of a line, and its number in the block.
type TextLine = (usize, String);

/// Where the next word starts.
fn word_end(text: &str, letter: usize) -> usize {
    let mut words = text.split_word_bound_indices();
    let next = words.find(|(at, word)| *at > letter && !word.trim().is_empty());
    next.map_or(text.len(), |it| it.0)
}

/// Where this word starts, or the one before it.
fn word_start(text: &str, letter: usize) -> usize {
    let words = text.split_word_bound_indices();
    let mut words = words.take_while(|(at, _)| *at < letter);
    let mut last = 0;
    for (at, word) in words.by_ref() {
        if !word.trim().is_empty() {
            last = at;
        }
    }
    last
}

fn letter_after(text: &str, letter: usize) -> usize {
    let next = text[letter..].graphemes(true).next();
    letter + next.map_or(0, str::len)
}

fn letter_before(text: &str, letter: usize) -> usize {
    let last = text[..letter].graphemes(true).next_back();
    letter - last.map_or(0, str::len)
}

/// The last letter that shows in this row. Behind it is the start of the next one.
fn row_end(text: &str, letters: &Range<usize>, is_last: bool) -> usize {
    match is_last {
        true => letters.end,
        false => letters.start + text[letters.clone()].trim_end().len(),
    }
}

impl Drawn {
    fn rows(&self) -> Vec<Row> {
        text_rows(&self.layout, self.align)
    }
}

/// The row with this letter.
fn row_of(rows: &[Row], letter: usize) -> Option<usize> {
    rows.iter().rposition(|it| it.letters.start <= letter)
}

/// How a caret before this letter looks.
pub(super) fn caret_bounds(rows: &[Row], letter: usize, high: Pixels) -> Option<Bounds<Pixels>> {
    let row = &rows[row_of(rows, letter)?];
    // Between two letters.
    let at = point(row.x_of(letter) - WIDE / 2., row.top);
    Some(Bounds::new(at, size(WIDE, high)))
}

impl Reader {
    pub fn has_caret(&self) -> bool {
        self.caret.get().is_some()
    }

    /// Puts the caret in the text, at what is selected or else at the first letter in view, or
    /// takes it away. `None` when there is no text in view.
    pub fn turn_caret(this: &Entity<Reader>, window: &mut Window, cx: &mut App) -> Option<bool> {
        let (is_on, selected, first) = {
            let it = this.read(cx);
            (it.has_caret(), it.selected(cx), it.place_in_view(None))
        };
        // This also takes the caret away. What the mouse selected can't go on beside it.
        TextSelection::clear(window, cx);
        if is_on {
            this.update(cx, |_, cx| cx.notify());
            return Some(false);
        }
        let end = Place {
            block: this.read(cx).blocks().len(),
            line: 0,
            letter: 0,
        };
        // All of the page has no last letter.
        let selected = selected.filter(|it| it.1 < end);
        let (anchor, at) = selected.or(first.map(|it| (it, it)))?;
        this.read(cx).focus.clone().focus(window, cx);
        this.update(cx, |it, cx| {
            it.put_caret((anchor, at), None, false, cx);
            cx.notify();
        });
        Some(true)
    }

    /// Moves the caret, with Shift also what is selected. Whether it was such a key.
    pub(super) fn press_caret(
        this: &Entity<Reader>,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let is_here = this.read(cx).focus.is_focused(window);
        let Some(caret) = this.read(cx).caret.get().filter(|_| is_here) else {
            return false;
        };
        let keys = &event.keystroke;
        let held = keys.modifiers;
        if keys.key == "escape" && !held.modified() {
            Reader::turn_caret(this, window, cx);
            return true;
        }
        // A Mac steps by word with Option.
        let by_word = if cfg!(target_os = "macos") {
            held.alt
        } else {
            held.control
        };
        let is_mac = cfg!(target_os = "macos");
        let is_other =
            held.platform || held.function || if is_mac { held.control } else { held.alt };
        let is_step = matches!(
            &*keys.key,
            "left" | "right" | "up" | "down" | "home" | "end"
        );
        if is_other || !is_step {
            return false;
        }
        this.update(cx, |it, cx| {
            it.step_caret(caret, &keys.key, by_word, held.shift, cx);
            cx.notify();
        });
        true
    }

    fn step_caret(&self, caret: Caret, key: &str, by_word: bool, selects: bool, cx: &mut App) {
        let (anchor, at) = (self.place(caret.anchor), self.place(caret.at));
        // Someone can have scrolled away from it. Then it goes on from what is in view.
        let is_near = |it: &Place| self.reveals.get() || self.is_painted(it.block);
        let Some(from) = at.filter(is_near).or_else(|| self.place_in_view(at)) else {
            return;
        };
        let anchor = anchor.unwrap_or(from);
        let is_selected = !selects && anchor != from;
        let (to, x) = match key {
            // The arrow only takes the selection away.
            "left" if is_selected && !by_word => (from.min(anchor), None),
            "right" if is_selected && !by_word => (from.max(anchor), None),
            "home" | "end" if by_word => (self.outer_place(key == "end", cx).unwrap_or(from), None),
            "home" | "end" => (self.row_place(from, key == "end", cx), None),
            "up" | "down" => self.place_in_row(from, key == "down", caret.x, cx),
            _ => (self.place_beside(from, key == "right", by_word, cx), None),
        };
        // The first or last line of the page can be one that isn't shown.
        let is_back = match key {
            "home" => !by_word,
            "end" => by_word,
            _ => matches!(key, "left" | "up"),
        };
        self.put_caret((if selects { anchor } else { to }, to), x, is_back, cx);
        match key {
            // What is between was never drawn, so nobody knows how far that is.
            "home" if by_word => self.list().scroll_to(Default::default()),
            "end" if by_word => self.list().scroll_to_end(),
            _ => {}
        }
        let heard = match self.selection(cx) {
            Some(it) => format!("Selected: {}", it.plain),
            None => {
                let text = self.text_of(to, cx);
                // The text can be another version than what was drawn.
                let start = text.floor_char_boundary(to.letter);
                match key {
                    "left" | "right" if by_word => text[start..word_end(&text, start)].to_string(),
                    "left" | "right" | "home" | "end" => {
                        text[start..letter_after(&text, start)].to_string()
                    }
                    _ => text,
                }
            }
        };
        let heard: String = heard.chars().take(MOST_HEARD).collect();
        *self.heard.borrow_mut() = SharedString::from(heard);
    }

    /// The window only has to know that something is selected, so that Ctrl+C and a press
    /// elsewhere work as for the mouse.
    fn put_caret(
        &self,
        (anchor, at): (Place, Place),
        x: Option<Pixels>,
        is_back: bool,
        cx: &mut App,
    ) {
        let (Some(from), Some(to)) = (self.key_of(anchor), self.key_of(at)) else {
            return;
        };
        self.caret.set(Some(Caret {
            anchor: from,
            at: to,
            x,
            is_back,
        }));
        self.handle.set_local_selection(anchor != at, cx);
        self.reveals.set(true);
        // A block that isn't drawn can't say where its caret is.
        if !self.painted.borrow().is_empty() && !self.is_painted(at.block) {
            self.list().scroll_to_reveal_item(at.block + 1);
        }
    }

    /// Whether the last frame had this block. Then its lines that weren't drawn aren't shown, such
    /// as the table of a chart.
    fn is_painted(&self, block: usize) -> bool {
        let id = self.id_of(block);
        id.is_some_and(|id| self.painted.borrow().contains(&id))
    }

    /// The caret came in a line that isn't shown. That is only known once its block was drawn.
    pub(super) fn is_caret_lost(&self) -> bool {
        let at = self.caret.get().and_then(|it| self.place(it.at));
        at.is_some_and(|at| self.is_painted(at.block) && self.drawn_line(at, |_| ()).is_none())
    }

    /// Takes the caret on to the next line that is shown, or back when there is none.
    pub(super) fn settle_caret(&self, cx: &mut App) {
        let Some(caret) = self.caret.get().filter(|_| self.is_caret_lost()) else {
            return;
        };
        let (Some(anchor), Some(at)) = (self.place(caret.anchor), self.place(caret.at)) else {
            return;
        };
        let line = |is_back: bool, cx: &App| {
            let (place, text) = self.line_beside(at, !is_back, cx)?;
            let letter = if is_back { text.len() } else { 0 };
            Some((Place { letter, ..place }, text, is_back))
        };
        let found = line(caret.is_back, cx).or_else(|| line(!caret.is_back, cx));
        let Some((to, text, is_back)) = found else {
            self.caret.set(None);
            return self.handle.set_local_selection(false, cx);
        };
        let selects = anchor != at;
        self.put_caret(
            (if selects { anchor } else { to }, to),
            caret.x,
            is_back,
            cx,
        );
        if !selects {
            *self.heard.borrow_mut() = text.chars().take(MOST_HEARD).collect::<String>().into();
        }
    }

    /// The lines of this block that are shown. Of one that wasn't drawn yet, all that aren't in a
    /// closed expand.
    fn lines_of(&self, block: usize, cx: &App) -> Vec<TextLine> {
        let (Some(it), Some(id)) = (self.blocks().get(block), self.id_of(block)) else {
            return Vec::new();
        };
        let Some(around) = self.around.borrow().clone() else {
            return Vec::new();
        };
        let mut lines = Copying::lines(block, it, &around, &|line| self.is_open((id, line)), cx);
        if self.is_painted(block) {
            let drawn = self.drawn.borrow();
            let drawn = drawn.iter().filter(|it| it.at.0 == id);
            let shown: HashSet<usize> = drawn.map(|it| it.at.1).collect();
            lines.retain(|it| shown.contains(&it.0));
        }
        lines
    }

    fn text_of(&self, at: Place, cx: &App) -> String {
        let lines = self.lines_of(at.block, cx).into_iter();
        let mut lines = lines.filter(|it| it.0 == at.line);
        lines.next().unwrap_or_default().1
    }

    /// The line before or after this one, in the order of the text.
    // ponytail: in a table the line below is the next cell. What is selected goes in that order too.
    fn line_beside(&self, at: Place, is_after: bool, cx: &App) -> Option<(Place, String)> {
        let place = |block: usize, (line, text): TextLine| {
            let place = Place {
                block,
                line,
                letter: 0,
            };
            (place, text)
        };
        let mut here = self.lines_of(at.block, cx).into_iter();
        if is_after {
            let mut here = here.filter(|it| it.0 > at.line);
            if let Some(line) = here.next() {
                return Some(place(at.block, line));
            }
            let mut next = at.block + 1..self.blocks().len();
            return next.find_map(|block| {
                let first = self.lines_of(block, cx).into_iter().next();
                first.map(|it| place(block, it))
            });
        }
        if let Some(line) = here.rfind(|it| it.0 < at.line) {
            return Some(place(at.block, line));
        }
        (0..at.block).rev().find_map(|block| {
            let last = self.lines_of(block, cx).pop();
            last.map(|it| place(block, it))
        })
    }

    fn outer_place(&self, is_end: bool, cx: &App) -> Option<Place> {
        if is_end {
            let end = Place {
                block: self.blocks().len(),
                line: 0,
                letter: 0,
            };
            let (place, text) = self.line_beside(end, false, cx)?;
            let letter = text.len();
            return Some(Place { letter, ..place });
        }
        let all = 0..self.blocks().len();
        all.into_iter().find_map(|block| {
            let (line, _) = self.lines_of(block, cx).into_iter().next()?;
            Some(Place {
                block,
                line,
                letter: 0,
            })
        })
    }

    fn place_beside(&self, from: Place, is_after: bool, by_word: bool, cx: &App) -> Place {
        let text = self.text_of(from, cx);
        let letter = text.floor_char_boundary(from.letter);
        let is_at_edge = letter == if is_after { text.len() } else { 0 };
        if is_at_edge {
            return match self.line_beside(from, is_after, cx) {
                Some((place, text)) => Place {
                    letter: if is_after { 0 } else { text.len() },
                    ..place
                },
                None => from,
            };
        }
        let letter = match (is_after, by_word) {
            (true, true) => word_end(&text, letter),
            (true, false) => letter_after(&text, letter),
            (false, true) => word_start(&text, letter),
            (false, false) => letter_before(&text, letter),
        };
        Place { letter, ..from }
    }

    /// The start or end of the row with the caret.
    fn row_place(&self, from: Place, is_end: bool, cx: &App) -> Place {
        let text = self.text_of(from, cx);
        let rows = self.drawn_line(from, Drawn::rows).unwrap_or_default();
        let whole = 0..text.len();
        let at = row_of(&rows, from.letter);
        let letters = at.map_or(whole, |at| rows[at].letters.clone());
        let is_last = at.is_none_or(|at| at + 1 == rows.len() || rows[at].is_last);
        // The text can be another version than what was drawn.
        let is_there = text.get(letters.clone()).is_some();
        let letter = match is_end {
            _ if !is_there => from.letter,
            true => row_end(&text, &letters, is_last),
            false => letters.start,
        };
        Place { letter, ..from }
    }

    /// The letter above or below, and how far to the right to stay.
    fn place_in_row(
        &self,
        from: Place,
        is_down: bool,
        x: Option<Pixels>,
        cx: &App,
    ) -> (Place, Option<Pixels>) {
        let rows = self.drawn_line(from, Drawn::rows).unwrap_or_default();
        let at = row_of(&rows, from.letter);
        let x = x.or(at.map(|at| rows[at].x_of(from.letter)));
        let text = self.text_of(from, cx);
        let in_row = |text: &str, rows: &[Row], at: usize| {
            let row = &rows[at];
            text.get(row.letters.clone())?;
            let last = row_end(text, &row.letters, row.is_last);
            let letter = row.letter_at(x?).clamp(row.letters.start, last);
            Some(text.floor_char_boundary(letter))
        };
        let beside = at.and_then(|at| match is_down {
            true => Some(at + 1).filter(|at| *at < rows.len()),
            false => at.checked_sub(1),
        });
        if let Some(letter) = beside.and_then(|at| in_row(&text, &rows, at)) {
            return (Place { letter, ..from }, x);
        }
        let Some((place, text)) = self.line_beside(from, is_down, cx) else {
            // The first and last line have nothing beside them.
            let letter = if is_down { text.len() } else { 0 };
            return (Place { letter, ..from }, None);
        };
        // One that wasn't drawn yet has no rows, so there it goes to the nearest end.
        let rows = self.drawn_line(place, Drawn::rows).unwrap_or_default();
        let row = if is_down {
            0
        } else {
            rows.len().saturating_sub(1)
        };
        let letter = (!rows.is_empty()).then(|| in_row(&text, &rows, row));
        let edge = if is_down { 0 } else { text.len() };
        let letter = letter.flatten().unwrap_or(edge);
        (Place { letter, ..place }, x)
    }

    /// A line as it was drawn last, also when it is above or below the view.
    fn drawn_line<R>(&self, at: Place, read: impl FnOnce(&Drawn) -> R) -> Option<R> {
        let id = self.id_of(at.block)?;
        let drawn = self.drawn.borrow();
        // The first row of a table that stays in view comes last.
        let line = drawn.iter().rev().find(|it| it.at == (id, at.line));
        line.map(read)
    }

    /// The letter in view that is nearest to this one, or the first.
    fn place_in_view(&self, to: Option<Place>) -> Option<Place> {
        let drawn = self.drawn.borrow();
        let places = drawn.iter().filter(|it| it.is_seen()).filter_map(|it| {
            let block = self.block_of(it.at.0)?;
            // Not a row that is above the view.
            let rows = it.rows();
            let row = rows.iter().find(|row| row.top >= it.seen.top() - px(1.));
            Some(Place {
                block,
                line: it.at.1,
                letter: row.map_or(0, |row| row.letters.start),
            })
        });
        let places: Vec<_> = places.collect();
        let (first, last) = (places.iter().min()?, places.iter().max()?);
        Some(match to {
            Some(to) if to > *last => *last,
            _ => *first,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let text = "One, two  três";
        assert_eq!(word_end(text, 0), 3, "a comma is a word of its own");
        assert_eq!(word_end(text, 3), 5);
        assert_eq!(word_end(text, 5), 10);
        assert_eq!(word_end(text, 10), text.len());
        assert_eq!(word_start(text, text.len()), 10);
        assert_eq!(word_start(text, 10), 5);
        assert_eq!(word_start(text, 0), 0);
    }

    #[test]
    fn letters() {
        let text = "a👩‍👩‍👧b";
        let end = text.len() - 1;
        assert_eq!(letter_after(text, 1), end);
        assert_eq!(letter_before(text, end), 1);
        assert_eq!(letter_after(text, text.len()), text.len());
        assert_eq!(letter_before(text, 0), 0);
    }
}
