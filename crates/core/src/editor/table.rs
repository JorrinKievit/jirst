//! Rows and columns of a table, also with cells over several of them.

use std::{cmp::Ordering, ops::Range, sync::Arc};

use serde_json::{Value, json};

use super::{
    Editor, Refused, Selection, Spot, TableAct,
    charts::renew,
    comments::without_comments,
    len,
    paste::plain,
    tree::{self, Holder, HolderNode, Node, Path, Place, fit, fit_from_cell, has_macro, short},
};
use crate::adf::{Align, Width};

/// Rows or columns of a table that follow each other, counted from 0.
#[derive(Clone, PartialEq, Debug)]
pub enum Lines {
    Rows(Range<usize>),
    Columns(Range<usize>),
}

/// More cells than this don't come in with one paste.
const MOST_CELLS: usize = 100_000;

/// What Confluence makes of a wide table and a full one, when it says that in pixels.
const WIDE: f32 = 1011.;
const FULL: f32 = 1800.;

/// Where a cell is.
#[derive(Clone, Debug)]
pub struct Area {
    /// In its row, not counting cells of other rows that reach into it.
    index: usize,
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    pub header: bool,
}

/// Where the cells of a table are, in the order of the document.
pub struct Grid {
    pub areas: Vec<Area>,
    pub rows: usize,
    pub columns: usize,
}

impl Grid {
    pub fn of(table: &HolderNode) -> Grid {
        let rows = table.children.len();
        // How many rows a cell above still reaches down, per column.
        let mut reach: Vec<usize> = Vec::new();
        let mut areas = Vec::new();
        for (row, node) in table.children.iter().enumerate() {
            let mut column = 0;
            for (index, cell) in node.children().iter().enumerate() {
                let Some(Holder::Cell {
                    header,
                    columns: wide,
                    rows: high,
                }) = cell.kind()
                else {
                    continue;
                };
                while reach.get(column).is_some_and(|rows| *rows > 0) {
                    column += 1;
                }
                let end = column + usize::from(*wide);
                let high = usize::from(*high).min(rows - row);
                reach.resize(reach.len().max(end), 0);
                reach[column..end].fill(high);
                areas.push(Area {
                    index,
                    rows: row..row + high,
                    columns: column..end,
                    header: *header,
                });
                column = end;
            }
            for rows in &mut reach {
                *rows = rows.saturating_sub(1);
            }
        }
        Grid {
            areas,
            rows,
            columns: reach.len(),
        }
    }

    /// How wide the columns are in pixels, with 0 for one without a width.
    pub fn widths(&self, table: &HolderNode) -> Vec<f32> {
        let widths = widths(table, self).unwrap_or_default();
        let mut widths: Vec<f32> = widths
            .iter()
            .map(|it| it.as_f64().unwrap_or(0.) as f32)
            .collect();
        widths.resize(self.columns, 0.);
        widths
    }

    pub fn is_header_row(&self, row: usize) -> bool {
        let mut cells = self.areas.iter().filter(|it| it.rows.contains(&row));
        cells.all(|it| it.header) && self.areas.iter().any(|it| it.rows.contains(&row))
    }

    pub fn is_header_column(&self, column: usize) -> bool {
        let mut cells = self.areas.iter().filter(|it| it.columns.contains(&column));
        cells.all(|it| it.header) && self.areas.iter().any(|it| it.columns.contains(&column))
    }

    /// Whether these can go to before another row or column.
    pub fn can_move(&self, lines: &Lines, to: usize) -> bool {
        self.order(lines, to).is_ok()
    }

    /// For each row or column after moving some to before another one, which one it was.
    fn order(&self, lines: &Lines, to: usize) -> Result<Vec<usize>, Refused> {
        let is_row = matches!(lines, Lines::Rows(_));
        let (range, count) = match lines {
            Lines::Rows(range) => (range, self.rows),
            Lines::Columns(range) => (range, self.columns),
        };
        if range.is_empty() || range.end > count || to > count {
            return Err(Refused::Nothing);
        }
        if (range.start..=range.end).contains(&to) {
            return Err(Refused::Edge);
        }
        let mut order: Vec<usize> = (0..to).filter(|at| !range.contains(at)).collect();
        order.extend(range.clone());
        order.extend((to..count).filter(|at| !range.contains(at)));
        let mut place = vec![0; count];
        for (new, old) in order.iter().enumerate() {
            place[*old] = new;
        }
        let stays = |it: &Area| {
            let mut own = if is_row {
                it.rows.clone()
            } else {
                it.columns.clone()
            };
            let start = own.start;
            own.all(|at| place[at] == place[start] + at - start)
        };
        match self.areas.iter().all(stays) {
            true => Ok(order),
            false => Err(Refused::MergedCells),
        }
    }

    /// How many cells start in a row before a column.
    fn before(&self, row: usize, column: usize) -> usize {
        let starts = |it: &&Area| it.rows.start == row && it.columns.start < column;
        self.areas.iter().filter(starts).count()
    }
}

/// What is selected of a table.
pub(super) struct Selected {
    pub(super) path: Path,
    grid: Grid,
    rows: Range<usize>,
    columns: Range<usize>,
    /// The selection starts and ends in one cell, so it can be a part of its text.
    is_one: bool,
}

impl Selected {
    /// The cells that are at least partly in it.
    fn areas(&self) -> Vec<Area> {
        let areas = self.grid.areas.iter();
        let is_in = |it: &&Area| meets(&it.rows, &self.rows) && meets(&it.columns, &self.columns);
        areas.filter(is_in).cloned().collect()
    }

    /// Where those cells are in the document.
    pub(super) fn cells(&self) -> Vec<Path> {
        let path = |it: Area| [&self.path[..], &[it.rows.start, it.index]].concat();
        self.areas().into_iter().map(path).collect()
    }
}

fn meets(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Whether a range is either all in another one, or not at all.
fn is_whole(part: &Range<usize>, of: &Range<usize>) -> bool {
    !meets(part, of) || part.start >= of.start && part.end <= of.end
}

impl Editor {
    /// Makes one cell of the selected ones, with what is in all of them.
    pub fn merge_cells(&mut self) -> Result<(), Refused> {
        self.once(Editor::merge)
    }

    fn merge(&mut self) -> Result<(), Refused> {
        let selected = self.table().ok_or(Refused::Nothing)?;
        let areas = selected.areas();
        let within = |it: &Area| {
            it.rows.start >= selected.rows.start
                && it.rows.end <= selected.rows.end
                && it.columns.start >= selected.columns.start
                && it.columns.end <= selected.columns.end
        };
        if !areas.iter().all(within) {
            return Err(Refused::MergedCells);
        }
        let [first, others @ ..] = &areas[..] else {
            return Err(Refused::Nothing);
        };
        if others.is_empty() {
            return Err(Refused::Nothing);
        }
        let table = self.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
        let widths = widths(table, &selected.grid);
        let mut children: Vec<Node> = Vec::new();
        for area in &areas {
            let cell = cell_mut(table, area).ok_or(Refused::Nothing)?;
            if !cell.children.iter().all(Node::is_blank) {
                children.extend(cell.children.iter().cloned());
            }
        }
        // From the back, so the places of the others stay right.
        for area in others.iter().rev() {
            if let Some(cells) = cells(table, area.rows.start) {
                cells.remove(area.index);
            }
        }
        let cell = cell_mut(table, first).ok_or(Refused::Nothing)?;
        if !children.is_empty() {
            cell.children = children;
        }
        cell.set_kind(Holder::Cell {
            header: first.header,
            columns: selected.columns.len() as u16,
            rows: selected.rows.len() as u16,
        });
        if let Some(widths) = &widths {
            set_cell_widths(cell, &widths[selected.columns.clone()]);
        }
        // Rows without a cell of their own.
        for row in selected.rows.clone().rev() {
            if table.children[row].children().is_empty() {
                let grid = Grid::of(table);
                delete_row(table, &grid, row);
            }
        }
        if self.path(self.selection.head.text).is_none()
            || self.path(self.selection.anchor.text).is_none()
        {
            self.caret_in_table(&selected.path, selected.rows.start, selected.columns.start);
        }
        Ok(())
    }

    /// Makes separate cells again of the one with the caret. All that is in it stays in the first.
    pub fn split_cell(&mut self) -> Result<(), Refused> {
        self.once(Editor::split)
    }

    fn split(&mut self) -> Result<(), Refused> {
        let selection = self.selection;
        self.selection.anchor = selection.head;
        let selected = self.table().ok_or(Refused::Nothing)?;
        self.selection = selection;
        let area = selected.areas().pop().ok_or(Refused::Nothing)?;
        if area.rows.len() == 1 && area.columns.len() == 1 {
            return Err(Refused::Nothing);
        }
        let table = self.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
        let widths = widths(table, &selected.grid);
        let cell = cell_mut(table, &area).ok_or(Refused::Nothing)?;
        cell.set_kind(Holder::Cell {
            header: area.header,
            columns: 1,
            rows: 1,
        });
        let cell = cell.clone();
        for row in area.rows.clone().rev() {
            let mut new = Vec::new();
            for column in area.columns.clone() {
                let mut one = cell.like(vec![Node::blank()]);
                if let Some(widths) = &widths {
                    set_cell_widths(&mut one, &widths[column..=column]);
                }
                new.push(Node::Holder(one.into()));
            }
            let mut at = selected.grid.before(row, area.columns.start);
            if row == area.rows.start {
                new.remove(0);
                at += 1;
            }
            if let Some(cells) = cells(table, row) {
                cells.splice(at..at, new);
            }
        }
        if let Some(widths) = &widths
            && let Some(cell) = cell_mut(table, &area)
        {
            set_cell_widths(cell, &widths[area.columns.start..=area.columns.start]);
        }
        Ok(())
    }

    /// The colour behind the selected cells, such as `#deebff`. `None` takes it away.
    pub fn set_cell_colour(&mut self, colour: Option<&str>) -> Result<(), Refused> {
        self.once(|it| it.colour_cells(colour))
    }

    fn colour_cells(&mut self, colour: Option<&str>) -> Result<(), Refused> {
        let selected = self.table().ok_or(Refused::Nothing)?;
        let table = self.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
        for area in selected.areas() {
            if let Some(cell) = cell_mut(table, &area) {
                cell.set_attr("background", json!(colour));
            }
        }
        Ok(())
    }

    /// How wide each column of a table is in pixels, with 0 for one without a width.
    pub fn set_widths(&mut self, table: u64, widths: &[f32]) -> Result<(), Refused> {
        self.once(|it| it.give_columns(table, widths))
    }

    /// Another width for the whole table, in pixels when it has a `size`, and what its columns
    /// get of that.
    pub fn size_table(
        &mut self,
        table: u64,
        widths: &[f32],
        to: Width,
        size: Option<f32>,
    ) -> Result<(), Refused> {
        if size.is_some_and(|size| !(size > 0. && size.is_finite())) {
            return Err(Refused::NotAllowed);
        }
        self.once(|it| {
            it.give_columns(table, widths)?;
            let path = it.path(table).ok_or(Refused::Nothing)?;
            let table = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let is_centred = table.look().align == Align::Center;
            let layout = match to {
                // Confluence can only say one of the two.
                _ if is_centred => "center",
                Width::Wide => "wide",
                Width::Full => "full-width",
                Width::Text => "align-start",
            };
            let size = size.or(match to {
                Width::Wide if is_centred => Some(WIDE),
                Width::Full if is_centred => Some(FULL),
                _ => None,
            });
            table.set_attr("layout", json!(layout));
            table.set_attr("width", size.map_or(Value::Null, short));
            Ok(())
        })
    }

    /// Puts an empty row or column before the start of `at`, with the caret in it.
    pub fn add_line(&mut self, table: u64, at: Lines) -> Result<(), Refused> {
        self.once(|it| {
            let path = it.path(table).ok_or(Refused::Nothing)?;
            let table = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let grid = Grid::of(table);
            match at {
                Lines::Rows(Range { start, .. }) if start <= grid.rows => {
                    add_row(table, &grid, start);
                    it.caret_in_table(&path, start, 0);
                }
                Lines::Columns(Range { start, .. }) if start <= grid.columns => {
                    add_column(table, &grid, start);
                    it.charts_follow(&path, &|at| Some(at + usize::from(at >= start)));
                    it.caret_in_table(&path, 0, start);
                }
                _ => return Err(Refused::Nothing),
            }
            Ok(())
        })
    }

    fn give_columns(&mut self, table: u64, widths: &[f32]) -> Result<(), Refused> {
        if !widths.iter().all(|width| width.is_finite() && *width >= 0.) {
            return Err(Refused::NotAllowed);
        }
        let path = self.path(table).ok_or(Refused::Nothing)?;
        let table = self.holder_mut(&path).ok_or(Refused::Nothing)?;
        let grid = Grid::of(table);
        if table.kind != Holder::Table || grid.columns != widths.len() {
            return Err(Refused::Nothing);
        }
        let none = widths.iter().all(|width| *width == 0.);
        let widths: Vec<_> = widths.iter().map(|width| short(*width)).collect();
        match none {
            true => {
                for area in &grid.areas {
                    if let Some(cell) = cell_mut(table, area) {
                        cell.set_attr("colwidth", Value::Null);
                    }
                }
            }
            false => give_widths(table, &widths),
        }
        Ok(())
    }

    /// Sorts the rows by the column with the caret. Rows of headings at the top stay there, and
    /// empty cells come last.
    pub fn sort_rows(&mut self, descending: bool) -> Result<(), Refused> {
        self.once(|it| it.sort(descending))
    }

    fn sort(&mut self, descending: bool) -> Result<(), Refused> {
        let selected = self.table().ok_or(Refused::Nothing)?;
        let grid = &selected.grid;
        let is_one = |it: &Area| it.rows.len() == 1 && it.columns.len() == 1;
        if !grid.areas.iter().all(is_one) {
            return Err(Refused::MergedCells);
        }
        let head = self
            .path(self.selection.head.text)
            .ok_or(Refused::Nothing)?;
        let column = head[selected.path.len() + 1];
        let first = (0..grid.rows).take_while(|row| grid.is_header_row(*row));
        let mut first = first.count();
        if first == grid.rows {
            // All of them are headings, so only the top one is above the others.
            first = 1;
        }
        let table = self.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
        let words = |row: &Node| {
            let cell = row.children().get(column);
            Sorted::of(&cell.map_or(String::new(), |cell| plain(cell.children())))
        };
        table.children[first..].sort_by_cached_key(|row| {
            let words = words(row);
            let is_empty = words == Sorted::Empty;
            (is_empty, Turned(words, descending))
        });
        Ok(())
    }

    /// The innermost table that the whole selection is in, where its cells are, and which rows and
    /// columns are selected.
    pub(super) fn table(&self) -> Option<Selected> {
        let [(from, _), (to, _)] = self.ends()?;
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let is_table =
            |depth: &usize| self.node(&from[..*depth]).and_then(Node::kind) == Some(&Holder::Table);
        // With a table in an expand in a cell, this is the innermost one.
        let depth = (1..=common.min(from.len() - 1)).rev().find(is_table)?;
        let grid = Grid::of(self.holder_at(&from[..depth])?);
        let cell = |leaf: &[usize]| {
            let is = |it: &&Area| it.rows.start == leaf[depth] && it.index == leaf[depth + 1];
            grid.areas.iter().find(is).cloned()
        };
        let (a, b) = (cell(&from)?, cell(&to)?);
        Some(Selected {
            is_one: from[..depth + 2] == to[..depth + 2],
            path: from[..depth].to_vec(),
            rows: a.rows.start.min(b.rows.start)..a.rows.end.max(b.rows.end),
            columns: a.columns.start.min(b.columns.start)..a.columns.end.max(b.columns.end),
            grid,
        })
    }

    /// The cells that are selected, when it are several. Then it is never a part of the text in
    /// them, and never a cell beside them.
    pub(super) fn selected_cells(&self) -> Option<Selected> {
        self.table().filter(|it| !it.is_one)
    }

    /// The table that the selection is in, with its rows and columns.
    pub fn selected_lines(&self) -> Option<(u64, Range<usize>, Range<usize>)> {
        let selected = self.table()?;
        let key = self.node(&selected.path)?.key();
        Some((key, selected.rows, selected.columns))
    }

    /// Whether the caret is in a cell with nothing in it.
    pub(super) fn is_in_empty_cell(&self) -> bool {
        self.table().filter(|it| it.is_one).is_some_and(|it| {
            it.cells()
                .iter()
                .all(|cell| matches!(self.children(cell), [node] if node.is_blank()))
        })
    }

    /// Whether several cells are selected.
    pub fn has_cells(&self) -> bool {
        self.selected_cells().is_some()
    }

    /// The keys of the texts in the selected cells, when there are several.
    pub fn texts_in_cells(&self) -> Option<Vec<u64>> {
        let selected = self.selected_cells()?;
        let leaves = selected
            .cells()
            .into_iter()
            .flat_map(|cell| self.leaves(cell));
        Some(
            leaves
                .filter_map(|it| Some(self.node(&it)?.key()))
                .collect(),
        )
    }

    /// The texts and whole blocks in something.
    pub(super) fn leaves(&self, inside: Path) -> Vec<Path> {
        let first = tree::end_leaf(self.children(&inside), false);
        let mut next = first.map(|leaf| [&inside[..], &leaf].concat());
        let mut all = Vec::new();
        while let Some(path) = next.filter(|path| path.starts_with(&inside)) {
            next = tree::next_leaf(&self.nodes, &path, true);
            all.push(path);
        }
        all
    }

    /// Selects whole rows or columns.
    pub fn select_lines(&mut self, table: u64, lines: Lines) {
        let Some(grid) = self
            .path(table)
            .and_then(|it| self.holder_at(&it))
            .map(Grid::of)
        else {
            return;
        };
        let (rows, columns) = match lines {
            Lines::Rows(rows) => (rows, 0..grid.columns),
            Lines::Columns(columns) => (0..grid.rows, columns),
        };
        let end = |row: usize, column: usize, last: bool| {
            let covers = |it: &&Area| it.rows.contains(&row) && it.columns.contains(&column);
            let area = grid.areas.iter().find(covers)?;
            let cell = [&self.path(table)?[..], &[area.rows.start, area.index]].concat();
            let leaf = tree::end_leaf(self.children(&cell), last)?;
            let node = self.node(&[cell, leaf].concat())?;
            let at = if last { len(node) } else { 0 };
            Some(Spot {
                text: node.key(),
                at,
            })
        };
        let last = (rows.end.checked_sub(1), columns.end.checked_sub(1));
        if let (Some(row), Some(column)) = last
            && let Some(anchor) = end(rows.start, columns.start, false)
            && let Some(head) = end(row, column, true)
        {
            self.select(Selection { anchor, head });
        }
    }

    /// Moves rows or columns to before another one, or to the end.
    pub fn move_lines(&mut self, table: u64, lines: Lines, to: usize) -> Result<(), Refused> {
        self.once(|it| {
            let path = it.path(table).ok_or(Refused::Nothing)?;
            it.put_lines(&path, lines, to)
        })
    }

    fn put_lines(&mut self, path: &[usize], lines: Lines, to: usize) -> Result<(), Refused> {
        let table = self.holder_mut(path).ok_or(Refused::Nothing)?;
        if table.kind != Holder::Table {
            return Err(Refused::Nothing);
        }
        let grid = Grid::of(table);
        let order = grid.order(&lines, to)?;
        let mut places = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            places[*old] = new;
        }
        let place = |old: usize| places.get(old).copied().unwrap_or(old);
        let is_row = matches!(lines, Lines::Rows(_));
        let heads = Heads::of(&grid);
        let widths = widths(table, &grid);
        if is_row {
            let old = std::mem::take(&mut table.children);
            table.children = order.iter().map(|at| old[*at].clone()).collect();
            if let Some(widths) = widths {
                give_widths(table, &widths);
            }
        } else {
            for row in 0..grid.rows {
                let areas = grid.areas.iter().filter(|it| it.rows.start == row);
                let mut to: Vec<usize> = areas.map(|it| place(it.columns.start)).collect();
                if let Some(cells) = cells(table, row).filter(|it| it.len() == to.len()) {
                    let mut all: Vec<_> = to.drain(..).zip(std::mem::take(cells)).collect();
                    all.sort_by_key(|(at, _)| *at);
                    *cells = all.into_iter().map(|(_, cell)| cell).collect();
                }
            }
            if let Some(widths) = widths {
                let widths: Vec<_> = order.iter().map(|at| widths[*at].clone()).collect();
                give_widths(table, &widths);
            }
        }
        heads.keep(table);
        if !is_row {
            self.charts_follow(path, &|at| Some(place(at)));
        }
        Ok(())
    }

    /// Puts copies of the selected rows or columns after them.
    fn copy_lines(&mut self, selected: &Selected, is_row: bool) -> Result<(), Refused> {
        let Selected {
            path,
            grid,
            rows,
            columns,
            ..
        } = selected;
        let mut here = self.table_ids();
        let table = self.holder_mut(path).ok_or(Refused::Nothing)?;
        let of = |it: &Area| {
            if is_row {
                it.rows.clone()
            } else {
                it.columns.clone()
            }
        };
        let range = if is_row { rows } else { columns };
        if !grid.areas.iter().all(|it| is_whole(&of(it), range)) {
            return Err(Refused::MergedCells);
        }
        let heads = Heads::of(grid);
        let widths = widths(table, grid);
        let mut copy = |nodes: &[Node]| -> Vec<Node> {
            let nodes = without_comments(nodes, &|_| true);
            renew(nodes.iter().map(Node::copy).collect(), &mut here)
        };
        if is_row {
            let new = copy(&table.children[rows.clone()]);
            table.children.splice(rows.end..rows.end, new);
        } else {
            for row in 0..grid.rows {
                let (from, to) = (grid.before(row, range.start), grid.before(row, range.end));
                if let Some(cells) = cells(table, row).filter(|it| to <= it.len()) {
                    let new = copy(&cells[from..to]);
                    cells.splice(to..to, new);
                }
            }
            if let Some(mut widths) = widths {
                let own = widths[range.clone()].to_vec();
                widths.splice(range.end..range.end, own);
                give_widths(table, &widths);
            }
        }
        heads.keep(table);
        if !is_row {
            let (end, more) = (range.end, range.len());
            self.charts_follow(path, &|at| Some(if at < end { at } else { at + more }));
        }
        Ok(())
    }

    /// The selected cells as a table of their own.
    pub(super) fn copied_cells(&self) -> Option<Node> {
        let selected = self.selected_cells()?;
        let table = self.holder_at(&selected.path)?;
        let mut rows: Vec<Node> = Vec::new();
        for row in selected.rows.clone() {
            let Some(Node::Holder(row)) = table.children.get(row) else {
                return None;
            };
            let mut row = HolderNode::clone(row);
            row.children.clear();
            rows.push(Node::Holder(row.into()));
        }
        let part = |a: &Range<usize>, b: &Range<usize>| a.start.max(b.start)..a.end.min(b.end);
        let mut areas = selected.areas();
        // One that starts above them comes in the first row, at its own column.
        areas.sort_by_key(|it| (it.rows.start.max(selected.rows.start), it.columns.start));
        for area in areas {
            let Node::Holder(cell) = &table.children[area.rows.start].children()[area.index] else {
                continue;
            };
            let (high, wide) = (
                part(&area.rows, &selected.rows),
                part(&area.columns, &selected.columns),
            );
            let mut cell = HolderNode::clone(cell);
            if wide.len() != area.columns.len() {
                cell.set_attr("colwidth", Value::Null);
            }
            cell.set_kind(Holder::Cell {
                header: area.header,
                columns: wide.len() as u16,
                rows: high.len() as u16,
            });
            if let Node::Holder(row) = &mut rows[high.start - selected.rows.start] {
                Arc::make_mut(row).children.push(Node::Holder(cell.into()));
            }
        }
        let mut copy = table.clone();
        copy.children = rows;
        Some(Node::Holder(copy.into()))
    }

    /// Fills cells with those of another table, from the one with the caret on. Adds the rows and
    /// columns that are missing. `false` when the caret isn't in a table.
    pub(super) fn paste_cells(&mut self, from: &HolderNode) -> bool {
        let Some(selected) = self.table() else {
            return false;
        };
        let source = Grid::of(from);
        let (top, left) = (selected.rows.start, selected.columns.start);
        let grid = &selected.grid;
        let rows = grid.rows.max(top + source.rows);
        let columns = grid.columns.max(left + source.columns);
        let in_macro = self.is_in_macro(&selected.path);
        if source.areas.is_empty()
            || rows * columns > MOST_CELLS
            || in_macro && from.children.iter().any(has_macro)
        {
            return false;
        }
        let place = (top..top + source.rows, left..left + source.columns);
        let Some(table) = self.holder_mut(&selected.path) else {
            return false;
        };
        let mut widths = widths(table, grid);
        if let Some(widths) = &mut widths {
            widths.resize(columns, json!(0));
        }
        let heads =
            (0..columns).map(|at| at < grid.columns && grid.rows > 1 && grid.is_header_column(at));
        let heads: Vec<bool> = heads.collect();
        let is_head = |row: usize, column: usize| {
            let covers = |it: &&Area| it.rows.contains(&row) && it.columns.contains(&column);
            match grid.areas.iter().find(covers) {
                Some(area) => area.header,
                None if row < grid.rows => grid.columns > 1 && grid.is_header_row(row),
                None => heads[column],
            }
        };
        // What a cell can't have comes below the table, as in `insert_blocks`.
        let mut left_out = Vec::new();
        // Each cell with where it starts, and which places are taken.
        let mut all: Vec<(usize, usize, Node)> = Vec::new();
        let mut taken = vec![false; rows * columns];
        let mut take = |rows: &Range<usize>, wide: &Range<usize>| {
            for row in rows.clone() {
                taken[row * columns + wide.start..row * columns + wide.end].fill(true);
            }
        };
        for area in &source.areas {
            let Some(Node::Holder(cell)) =
                from.children[area.rows.start].children().get(area.index)
            else {
                continue;
            };
            let (row, column) = (top + area.rows.start, left + area.columns.start);
            let mut new = HolderNode::new(
                Holder::Cell {
                    header: is_head(row, column),
                    columns: 1,
                    rows: 1,
                },
                fit_from_cell(cell.children.clone(), &mut left_out),
            );
            if new.children.is_empty() {
                new.children.push(Node::blank());
            }
            new.set_attr("background", cell.attr("background").clone());
            new.set_kind(Holder::Cell {
                header: is_head(row, column),
                columns: area.columns.len() as u16,
                rows: area.rows.len() as u16,
            });
            take(
                &(row..row + area.rows.len()),
                &(column..column + area.columns.len()),
            );
            all.push((row, column, Node::Holder(new.into())));
        }
        for area in &grid.areas {
            let is_in = meets(&area.rows, &place.0) && meets(&area.columns, &place.1);
            let Some(cell) = cell_mut(table, area) else {
                continue;
            };
            if !is_in {
                take(&area.rows, &area.columns);
                all.push((
                    area.rows.start,
                    area.columns.start,
                    Node::Holder(cell.clone().into()),
                ));
            } else if !place.0.contains(&area.rows.start) || !place.1.contains(&area.columns.start)
            {
                // It only reaches into them, so it gets smaller and its text stays.
                cell.set_kind(Holder::Cell {
                    header: area.header,
                    columns: 1,
                    rows: 1,
                });
                let (row, column) = (area.rows.start, area.columns.start);
                take(&(row..row + 1), &(column..column + 1));
                all.push((row, column, Node::Holder(cell.clone().into())));
            }
        }
        for row in 0..rows {
            for column in 0..columns {
                if !taken[row * columns + column] {
                    all.push((row, column, new_cell(is_head(row, column), None)));
                }
            }
        }
        all.sort_by_key(|(row, column, _)| (*row, *column));
        table
            .children
            .resize_with(rows, || Node::holder(Holder::Row, Vec::new()));
        for row in 0..rows {
            if let Some(cells) = cells(table, row) {
                cells.clear();
            }
        }
        for (row, _, cell) in all {
            if let Some(cells) = cells(table, row) {
                cells.push(cell);
            }
        }
        if let Some(widths) = widths {
            give_widths(table, &widths);
        }
        if !left_out.is_empty() {
            let mut rest = Vec::new();
            let mut left = fit(left_out, Place::Document, &mut rest);
            left.append(&mut rest);
            let below = selected.path[0] + 1;
            self.nodes.splice(below..below, left);
        }
        self.caret_in_table(&selected.path, place.0.end - 1, place.1.end - 1);
        let end = self
            .path(self.selection.head.text)
            .and_then(|path| self.wall_around(&path));
        if let Some(cell) = end
            && let Some(leaf) = tree::end_leaf(self.children(&cell), true)
        {
            self.put_caret_at(&[cell, leaf].concat(), true);
        }
        true
    }

    /// Where a table stands, when it isn't as wide as the text.
    pub fn set_table_align(&mut self, table: u64, align: Align) -> Result<(), Refused> {
        let name = match align {
            Align::Start => "align-start",
            Align::Center => "center",
            _ => return Err(Refused::NotAllowed),
        };
        self.once(|it| {
            let path = it.path(table).ok_or(Refused::Nothing)?;
            let table = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            if table.kind != Holder::Table {
                return Err(Refused::Nothing);
            }
            // The layout says both, so a wide one says its width in another way from now on.
            let look = table.look();
            let size = match look.width {
                Width::Text => None,
                Width::Wide => Some(WIDE),
                Width::Full => Some(FULL),
            };
            if let Some(size) = size.filter(|_| look.size.is_none()) {
                table.set_attr("width", short(size));
            }
            table.set_attr("layout", json!(name));
            Ok(())
        })
    }

    /// Changes the table that the selection is in, or says why not.
    pub fn table_act(&mut self, act: TableAct) -> Result<(), Refused> {
        self.once(|it| it.change_table(act))
    }

    /// Whether a change would leave nothing of the table.
    pub fn removes_table(&self, act: TableAct) -> bool {
        let Some(it) = self.table() else {
            return false;
        };
        match act {
            TableAct::DeleteTable => true,
            TableAct::DeleteRow => it.rows.len() == it.grid.rows,
            TableAct::DeleteColumn => it.columns.len() == it.grid.columns,
            _ => false,
        }
    }

    pub(super) fn change_table(&mut self, act: TableAct) -> Result<(), Refused> {
        let selected = self.table().ok_or(Refused::Nothing)?;
        match act {
            TableAct::DeleteTable => {
                self.remove_table(&selected.path);
                return Ok(());
            }
            TableAct::CopyRow => return self.copy_lines(&selected, true),
            TableAct::CopyColumn => return self.copy_lines(&selected, false),
            TableAct::RowUp | TableAct::RowDown | TableAct::ColumnBack | TableAct::ColumnOn => {
                let is_row = matches!(act, TableAct::RowUp | TableAct::RowDown);
                let (range, count) = match is_row {
                    true => (selected.rows.clone(), selected.grid.rows),
                    false => (selected.columns.clone(), selected.grid.columns),
                };
                let to = match act {
                    TableAct::RowUp | TableAct::ColumnBack => range.start.checked_sub(1),
                    _ => Some(range.end + 1).filter(|to| *to <= count),
                };
                let lines = if is_row {
                    Lines::Rows(range)
                } else {
                    Lines::Columns(range)
                };
                return self.put_lines(&selected.path, lines, to.ok_or(Refused::Edge)?);
            }
            TableAct::Merge => return self.merge(),
            TableAct::Split => return self.split(),
            TableAct::Sort { descending } => return self.sort(descending),
            TableAct::Colour(colour) => return self.colour_cells(colour),
            _ => {}
        }
        let Selected {
            path,
            grid,
            rows,
            columns,
            ..
        } = selected;
        let path = &path[..];
        let table = self.holder_mut(path).ok_or(Refused::Nothing)?;
        match act {
            TableAct::Numbered => {
                let on = !table.is_numbered();
                table.set_attr("isNumberColumnEnabled", json!(on));
            }
            TableAct::Fixed => {
                let on = !table.has_fixed_widths();
                table.set_attr("displayMode", if on { json!("fixed") } else { Value::Null });
            }
            TableAct::RowAbove => add_row(table, &grid, rows.start),
            TableAct::RowBelow => add_row(table, &grid, rows.end),
            TableAct::ColumnLeft => add_column(table, &grid, columns.start),
            TableAct::ColumnRight => add_column(table, &grid, columns.end),
            TableAct::DeleteRow => {
                for row in rows.clone().rev() {
                    let grid = Grid::of(table);
                    delete_row(table, &grid, row);
                }
            }
            TableAct::DeleteColumn => {
                for column in columns.clone().rev() {
                    let grid = Grid::of(table);
                    delete_column(table, &grid, column);
                }
            }
            TableAct::HeaderRow => {
                let on = !grid.is_header_row(0);
                // The corner belongs to the header column too.
                let column = !on
                    && grid.rows > 1
                    && (1..grid.rows).all(|row| {
                        let mut cells = grid.areas.iter();
                        cells.any(|it| {
                            it.header && it.rows.contains(&row) && it.columns.contains(&0)
                        })
                    });
                set_headers(table, &grid, on, |it| {
                    it.rows.start == 0 && !(column && it.columns.start == 0)
                });
            }
            TableAct::HeaderColumn => {
                let on = !grid.is_header_column(0);
                let row = !on
                    && grid.columns > 1
                    && (1..grid.columns).all(|column| {
                        let mut cells = grid.areas.iter();
                        cells.any(|it| {
                            it.header && it.columns.contains(&column) && it.rows.contains(&0)
                        })
                    });
                set_headers(table, &grid, on, |it| {
                    it.columns.start == 0 && !(row && it.rows.start == 0)
                });
            }
            // Done above.
            _ => {}
        }
        if table.children.iter().all(|row| row.children().is_empty()) {
            self.remove_table(path);
            return Ok(());
        }
        if self.path(self.selection.head.text).is_none()
            || self.path(self.selection.anchor.text).is_none()
        {
            self.caret_in_table(path, rows.start, columns.start);
        }
        match act {
            TableAct::ColumnLeft | TableAct::ColumnRight => {
                let new = if act == TableAct::ColumnLeft {
                    columns.start
                } else {
                    columns.end
                };
                self.charts_follow(path, &|at| Some(at + usize::from(at >= new)));
            }
            TableAct::DeleteColumn => self.charts_follow(path, &|at| match at {
                at if at < columns.start => Some(at),
                at => at.checked_sub(columns.len()).filter(|_| at >= columns.end),
            }),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn remove_table(&mut self, path: &[usize]) {
        // A line stays where it was, so the caret has somewhere to go.
        let blank = Node::blank();
        let key = blank.key();
        if let Some(node) = tree::node_at_mut(&mut self.nodes, path) {
            *node = blank;
        }
        self.put_caret(key, 0);
    }

    /// In the cell at a row and column, or the last one before it.
    fn caret_in_table(&mut self, path: &[usize], row: usize, column: usize) {
        let Some(table) = self.holder_at(path) else {
            return;
        };
        let grid = Grid::of(table);
        let row = row.min(grid.rows.saturating_sub(1));
        let column = column.min(grid.columns.saturating_sub(1));
        let covers = |it: &&Area| it.rows.contains(&row) && it.columns.contains(&column);
        let area = grid.areas.iter().find(covers).or(grid.areas.last());
        if let Some(area) = area {
            let cell = [path, &[area.rows.start, area.index]].concat();
            if let Some(leaf) = tree::end_leaf(self.children(&cell), false) {
                self.put_caret_at(&[cell, leaf].concat(), false);
            }
        }
    }
}

/// What rows are sorted by: numbers before words.
#[derive(PartialEq, PartialOrd)]
enum Sorted {
    Number(f64),
    Words(String),
    Empty,
}

impl Sorted {
    // ponytail: knows `1,234.5`, `1.234,5`, `€ 12` and `40%`. A date typed as words sorts as words.
    fn of(words: &str) -> Sorted {
        let words = words.trim();
        if words.is_empty() {
            return Sorted::Empty;
        }
        let number: String = words
            .trim_matches(|c: char| "€$£%".contains(c) || c.is_whitespace())
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        // The last sign stands before the decimals, unless it is one of thousands: `1.500`, but
        // not `0,125` or `1234,567`.
        let is_number = number.contains(|c: char| c.is_ascii_digit())
            && number
                .trim_start_matches(['-', '+'])
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == ',');
        // `1.234.567` is a number, and `12.01.2026` and `1.2.3` aren't.
        let is_number = is_number
            && ['.', ','].iter().all(|sign| {
                let mut groups = number.trim_start_matches(['-', '+']).split(*sign);
                let first = groups.next().unwrap_or_default().len();
                let rest: Vec<_> = groups
                    .map(|it| it.split(['.', ',']).next().unwrap_or_default().len())
                    .collect();
                // India writes `12,34,567`.
                rest.len() < 2
                    || (1..=3).contains(&first)
                        && rest.iter().all(|it| (2..=3).contains(it))
                        && rest.last() == Some(&3)
            });
        let last = number.rfind(['.', ',']);
        let decimals = last.filter(|at| {
            let sign = &number[*at..*at + 1];
            let other = if sign == "." { "," } else { "." };
            let before = number[..*at].trim_start_matches(['-', '+']);
            let is_thousands = number.len() - at == 4
                && (1..=3).contains(&before.len())
                && !before.starts_with('0')
                && !number.contains(other);
            number.matches(sign).count() == 1 && !is_thousands
        });
        let text: String = number
            .char_indices()
            .filter_map(|(at, c)| match c {
                '.' | ',' => (Some(at) == decimals).then_some('.'),
                c => Some(c),
            })
            .collect();
        match text
            .parse::<f64>()
            .ok()
            .filter(|it| is_number && it.is_finite())
        {
            Some(number) => Sorted::Number(number),
            None => Sorted::Words(words.to_lowercase()),
        }
    }
}

/// In the other direction when the second is `true`.
#[derive(PartialEq)]
struct Turned(Sorted, bool);

impl Eq for Turned {}

impl PartialOrd for Turned {
    fn partial_cmp(&self, other: &Turned) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Turned {
    fn cmp(&self, other: &Turned) -> Ordering {
        // `Sorted::of` never makes a number that can't be compared.
        let order = self.0.partial_cmp(&other.0).unwrap_or(Ordering::Equal);
        if self.1 { order.reverse() } else { order }
    }
}

/// Whether the first row or column has the headings, and nothing else has one. When rows and columns
/// move, that stays so.
struct Heads {
    row: bool,
    column: bool,
    is_usual: bool,
}

impl Heads {
    fn of(grid: &Grid) -> Heads {
        let (row, column) = (grid.is_header_row(0), grid.is_header_column(0));
        let usual =
            |it: &Area| it.header == (row && it.rows.start == 0 || column && it.columns.start == 0);
        Heads {
            row,
            column,
            is_usual: (row || column) && grid.areas.iter().all(usual),
        }
    }

    fn keep(&self, table: &mut HolderNode) {
        if !self.is_usual {
            return;
        }
        let grid = Grid::of(table);
        let is_head =
            |it: &Area| self.row && it.rows.start == 0 || self.column && it.columns.start == 0;
        set_headers(table, &grid, true, is_head);
        set_headers(table, &grid, false, |it| !is_head(it));
    }
}

/// How wide the columns are, when a cell says so.
fn widths(table: &HolderNode, grid: &Grid) -> Option<Vec<Value>> {
    let mut all = vec![json!(0); grid.columns];
    let mut found = false;
    // The first row that knows a column counts.
    for area in grid.areas.iter().rev() {
        let row = table.children.get(area.rows.start);
        let Some(Node::Holder(cell)) = row.and_then(|row| row.children().get(area.index)) else {
            continue;
        };
        let own = cell.attr("colwidth").as_array().into_iter().flatten();
        for (column, width) in area.columns.clone().zip(own) {
            all[column] = width.clone();
            found = true;
        }
    }
    found.then_some(all)
}

fn give_widths(table: &mut HolderNode, widths: &[Value]) {
    for area in &Grid::of(table).areas {
        if let Some(cell) = cell_mut(table, area) {
            set_cell_widths(cell, &widths[area.columns.clone()]);
        }
    }
}

fn set_cell_widths(cell: &mut HolderNode, widths: &[Value]) {
    cell.set_attr("colwidth", json!(widths));
}

fn cells(table: &mut HolderNode, row: usize) -> Option<&mut Vec<Node>> {
    match table.children.get_mut(row) {
        Some(Node::Holder(it)) => Some(&mut Arc::make_mut(it).children),
        _ => None,
    }
}

fn cell_mut<'a>(table: &'a mut HolderNode, area: &Area) -> Option<&'a mut HolderNode> {
    match cells(table, area.rows.start)?.get_mut(area.index) {
        Some(Node::Holder(it)) => Some(Arc::make_mut(it)),
        _ => None,
    }
}

fn change_rows(cell: &mut HolderNode, more: bool) {
    if let Holder::Cell {
        header,
        columns,
        rows,
    } = cell.kind
    {
        let rows = if more {
            rows.saturating_add(1)
        } else {
            rows.saturating_sub(1).max(1)
        };
        cell.set_kind(Holder::Cell {
            header,
            columns,
            rows,
        });
    }
}

fn new_cell(header: bool, width: Option<&Value>) -> Node {
    let cell = Holder::Cell {
        header,
        columns: 1,
        rows: 1,
    };
    let mut cell = HolderNode::new(cell, vec![Node::blank()]);
    if let Some(width) = width {
        set_cell_widths(&mut cell, std::slice::from_ref(width));
    }
    Node::Holder(cell.into())
}

fn add_row(table: &mut HolderNode, grid: &Grid, at: usize) {
    // Confluence reads the widths from the first row, which this can be.
    let widths = widths(table, grid);
    let mut cells = Vec::new();
    let mut column = 0;
    while column < grid.columns {
        let reaches =
            |it: &&Area| it.rows.start < at && it.rows.end > at && it.columns.contains(&column);
        if let Some(area) = grid.areas.iter().find(reaches) {
            if let Some(cell) = cell_mut(table, area) {
                change_rows(cell, true);
            }
            column = area.columns.end;
            continue;
        }
        let width = widths.as_ref().map(|widths| &widths[column]);
        let header = grid.rows > 1 && grid.is_header_column(column);
        cells.push(new_cell(header, width));
        column += 1;
    }
    let row = Node::holder(Holder::Row, cells);
    table.children.insert(at.min(table.children.len()), row);
}

fn add_column(table: &mut HolderNode, grid: &Grid, at: usize) {
    // Without this, Confluence would give the widths of the columns behind it to others.
    let width = widths(table, grid).map(|_| json!(0));
    for row in 0..grid.rows {
        let reaches =
            |it: &&Area| it.columns.start < at && it.columns.end > at && it.rows.contains(&row);
        if let Some(area) = grid.areas.iter().find(reaches) {
            if area.rows.start == row
                && let Some(cell) = cell_mut(table, area)
            {
                cell.change_columns(at - area.columns.start, true);
            }
            continue;
        }
        let header = grid.columns > 1 && grid.is_header_row(row);
        let index = grid.before(row, at);
        if let Some(cells) = cells(table, row) {
            cells.insert(index.min(cells.len()), new_cell(header, width.as_ref()));
        }
    }
}

fn delete_row(table: &mut HolderNode, grid: &Grid, row: usize) {
    // Cells that go on below this row move there.
    let mut moved = Vec::new();
    for area in grid
        .areas
        .iter()
        .filter(|it| it.rows.contains(&row) && it.rows.len() > 1)
    {
        if let Some(cell) = cell_mut(table, area) {
            change_rows(cell, false);
            if area.rows.start == row {
                moved.push((area.columns.start, cell.clone()));
            }
        }
    }
    for (i, (column, cell)) in moved.into_iter().enumerate() {
        let index = grid.before(row + 1, column) + i;
        if let Some(cells) = cells(table, row + 1) {
            cells.insert(index.min(cells.len()), Node::Holder(cell.into()));
        }
    }
    table.children.remove(row);
}

fn delete_column(table: &mut HolderNode, grid: &Grid, column: usize) {
    let mut areas: Vec<_> = grid.areas.iter().collect();
    areas.retain(|it| it.columns.contains(&column));
    for area in areas.into_iter().rev() {
        if area.columns.len() > 1 {
            if let Some(cell) = cell_mut(table, area) {
                cell.change_columns(column - area.columns.start, false);
            }
        } else if let Some(cells) = cells(table, area.rows.start) {
            cells.remove(area.index);
        }
    }
}

fn set_headers(table: &mut HolderNode, grid: &Grid, on: bool, which: impl Fn(&Area) -> bool) {
    for area in grid.areas.iter().filter(|it| which(it)) {
        if let Some(cell) = cell_mut(table, area)
            && let Holder::Cell { columns, rows, .. } = cell.kind
        {
            cell.set_kind(Holder::Cell {
                header: on,
                columns,
                rows,
            });
        }
    }
}
