//! Rows and columns of a table, also with cells over several of them.

use std::{ops::Range, sync::Arc};

use super::{
    Editor, TableAct,
    tree::{self, Holder, HolderNode, Node},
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

impl Editor {
    pub(super) fn change_table(&mut self, act: TableAct) {
        let Some([(from, _), (to, _)]) = self.ends() else {
            return;
        };
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let is_table =
            |depth: &usize| self.node(&from[..*depth]).and_then(Node::kind) == Some(&Holder::Table);
        // With a table in an expand in a cell, this is the innermost one.
        let Some(depth) = (1..=common.min(from.len() - 1)).rev().find(is_table) else {
            return;
        };
        let path = &from[..depth];
        if act == TableAct::DeleteTable {
            return self.remove_table(path);
        }
        let Some(table) = self.holder_at(path) else {
            return;
        };
        let grid = Grid::of(table);
        let cell = |leaf: &[usize]| {
            let is = |it: &&Area| it.rows.start == leaf[depth] && it.index == leaf[depth + 1];
            grid.areas.iter().find(is).cloned()
        };
        let (Some(a), Some(b)) = (cell(&from), cell(&to)) else {
            return;
        };
        let rows = a.rows.start.min(b.rows.start)..a.rows.end.max(b.rows.end);
        let columns = a.columns.start.min(b.columns.start)..a.columns.end.max(b.columns.end);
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

fn new_cell(header: bool) -> Node {
    let cell = Holder::Cell {
        header,
        columns: 1,
        rows: 1,
    };
    Node::holder(cell, vec![Node::blank()])
}

fn add_row(table: &mut HolderNode, grid: &Grid, at: usize) {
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
        cells.push(new_cell(grid.rows > 1 && grid.is_header_column(column)));
        column += 1;
    }
    let row = Node::holder(Holder::Row, cells);
    table.children.insert(at.min(table.children.len()), row);
}

fn add_column(table: &mut HolderNode, grid: &Grid, at: usize) {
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
            cells.insert(index.min(cells.len()), new_cell(header));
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
