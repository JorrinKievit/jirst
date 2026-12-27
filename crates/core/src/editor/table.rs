//! Rows and columns of a table, also with cells over several of them.

use std::{cmp::Ordering, ops::Range, sync::Arc};

use serde_json::{Value, json};

use super::{
    Editor, Refused, TableAct,
    paste::plain,
    tree::{self, Holder, HolderNode, Node, Path, short},
};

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

    fn is_header_row(&self, row: usize) -> bool {
        let mut cells = self.areas.iter().filter(|it| it.rows.contains(&row));
        cells.all(|it| it.header) && self.areas.iter().any(|it| it.rows.contains(&row))
    }

    fn is_header_column(&self, column: usize) -> bool {
        let mut cells = self.areas.iter().filter(|it| it.columns.contains(&column));
        cells.all(|it| it.header) && self.areas.iter().any(|it| it.columns.contains(&column))
    }

    /// How many cells start in a row before a column.
    fn before(&self, row: usize, column: usize) -> usize {
        let starts = |it: &&Area| it.rows.start == row && it.columns.start < column;
        self.areas.iter().filter(starts).count()
    }
}

/// What is selected of a table.
struct Selected {
    path: Path,
    grid: Grid,
    rows: Range<usize>,
    columns: Range<usize>,
}

impl Selected {
    /// The cells that are at least partly in it.
    fn areas(&self) -> Vec<Area> {
        let meets = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
        let areas = self.grid.areas.iter();
        let is_in = |it: &&Area| meets(&it.rows, &self.rows) && meets(&it.columns, &self.columns);
        areas.filter(is_in).cloned().collect()
    }
}

impl Editor {
    /// Makes one cell of the selected ones, with what is in all of them.
    pub fn merge_cells(&mut self) -> Result<(), Refused> {
        self.once(|it| {
            let selected = it.table().ok_or(Refused::Nothing)?;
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
            let table = it.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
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
            if it.path(it.selection.head.text).is_none()
                || it.path(it.selection.anchor.text).is_none()
            {
                it.caret_in_table(&selected.path, selected.rows.start, selected.columns.start);
            }
            Ok(())
        })
    }

    /// Makes separate cells again of the one with the caret. All that is in it stays in the first.
    pub fn split_cell(&mut self) -> Result<(), Refused> {
        self.once(|it| {
            let selection = it.selection;
            it.selection.anchor = selection.head;
            let selected = it.table().ok_or(Refused::Nothing)?;
            it.selection = selection;
            let area = selected.areas().pop().ok_or(Refused::Nothing)?;
            if area.rows.len() == 1 && area.columns.len() == 1 {
                return Err(Refused::Nothing);
            }
            let table = it.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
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
        })
    }

    /// The colour behind the selected cells, such as `#deebff`. `None` takes it away.
    pub fn set_cell_colour(&mut self, colour: Option<&str>) -> Result<(), Refused> {
        self.once(|it| {
            let selected = it.table().ok_or(Refused::Nothing)?;
            let table = it.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
            for area in selected.areas() {
                if let Some(cell) = cell_mut(table, &area) {
                    cell.set_attr("background", json!(colour));
                }
            }
            Ok(())
        })
    }

    /// How wide each column of a table is in pixels, with 0 for one without a width.
    pub fn set_widths(&mut self, table: u64, widths: &[f32]) -> Result<(), Refused> {
        if !widths.iter().all(|width| width.is_finite() && *width >= 0.) {
            return Err(Refused::NotAllowed);
        }
        self.once(|it| {
            let path = it.path(table).ok_or(Refused::Nothing)?;
            let table = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let grid = Grid::of(table);
            if table.kind != Holder::Table || grid.columns != widths.len() {
                return Err(Refused::Nothing);
            }
            let none = widths.iter().all(|width| *width == 0.);
            let widths: Vec<_> = widths.iter().map(|width| short(*width)).collect();
            for area in &grid.areas {
                match cell_mut(table, area) {
                    Some(cell) if none => cell.set_attr("colwidth", Value::Null),
                    Some(cell) => set_cell_widths(cell, &widths[area.columns.clone()]),
                    None => {}
                }
            }
            Ok(())
        })
    }

    /// Sorts the rows by the column with the caret. Rows of headings at the top stay there, and
    /// empty cells come last.
    pub fn sort_rows(&mut self, descending: bool) -> Result<(), Refused> {
        self.once(|it| {
            let selected = it.table().ok_or(Refused::Nothing)?;
            let grid = &selected.grid;
            let is_one = |it: &Area| it.rows.len() == 1 && it.columns.len() == 1;
            if !grid.areas.iter().all(is_one) {
                return Err(Refused::MergedCells);
            }
            let head = it.path(it.selection.head.text).ok_or(Refused::Nothing)?;
            let column = head[selected.path.len() + 1];
            let first = (0..grid.rows).take_while(|row| grid.is_header_row(*row));
            let mut first = first.count();
            if first == grid.rows {
                // All of them are headings, so only the top one is above the others.
                first = 1;
            }
            let table = it.holder_mut(&selected.path).ok_or(Refused::Nothing)?;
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
        })
    }

    /// The innermost table that the whole selection is in, where its cells are, and which rows and
    /// columns are selected.
    fn table(&self) -> Option<Selected> {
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
            path: from[..depth].to_vec(),
            rows: a.rows.start.min(b.rows.start)..a.rows.end.max(b.rows.end),
            columns: a.columns.start.min(b.columns.start)..a.columns.end.max(b.columns.end),
            grid,
        })
    }

    pub(super) fn change_table(&mut self, act: TableAct) {
        let Some(Selected {
            path,
            grid,
            rows,
            columns,
        }) = self.table()
        else {
            return;
        };
        let path = &path[..];
        if act == TableAct::DeleteTable {
            return self.remove_table(path);
        }
        let Some(table) = self.holder_mut(path) else {
            return;
        };
        match act {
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
            TableAct::DeleteTable => {}
        }
        if table.children.iter().all(|row| row.children().is_empty()) {
            return self.remove_table(path);
        }
        if self.path(self.selection.head.text).is_none()
            || self.path(self.selection.anchor.text).is_none()
        {
            self.caret_in_table(path, rows.start, columns.start);
        }
    }

    fn remove_table(&mut self, path: &[usize]) {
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
